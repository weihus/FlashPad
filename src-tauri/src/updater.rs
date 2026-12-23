use std::{sync::Mutex, time::Duration};

use serde::Serialize;
use tauri::{
    async_runtime, menu::MenuItem, utils::config::BundleType, AppHandle, Emitter, Manager,
};
use tauri_plugin_opener::OpenerExt;
use tauri_plugin_updater::{Update, UpdaterExt};

use crate::{window_layout, MAIN_WINDOW};

const RELEASES: &str = "https://github.com/weihus/FlashPad/releases/latest";
const CHECK_TIMEOUT: Duration = Duration::from_secs(15);
const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(10 * 60);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
enum Status {
    Disabled,
    Manual,
    Idle,
    Checking,
    Current,
    CheckFailed,
    Available,
    Downloading,
    DownloadFailed,
    Ready,
    Installing,
    InstallFailed,
}

impl Status {
    fn can_check(self) -> bool {
        matches!(self, Self::Idle | Self::Current | Self::CheckFailed)
    }

    fn can_download(self) -> bool {
        matches!(self, Self::Available | Self::DownloadFailed)
    }

    fn can_install(self) -> bool {
        matches!(self, Self::Ready | Self::InstallFailed)
    }

    fn tray_label(self) -> &'static str {
        match self {
            Self::Disabled | Self::Manual => "打开版本下载页…",
            Self::Checking => "正在检查更新…",
            Self::Available | Self::DownloadFailed => "有新版本…",
            Self::Downloading => "正在下载更新…",
            Self::Ready | Self::InstallFailed => "更新已下载…",
            Self::Installing => "正在安装更新…",
            _ => "检查更新…",
        }
    }
}

#[derive(Clone, Serialize)]
pub struct UpdateView {
    revision: u64,
    status: Status,
    version: Option<String>,
    percent: Option<u8>,
}

struct UpdateState {
    view: UpdateView,
    candidate: Option<Update>,
    payload: Option<Vec<u8>>,
    panel_requested: bool,
}

impl UpdateState {
    fn status(&mut self, status: Status) {
        self.view.revision += 1;
        self.view.status = status;
        self.view.percent = None;
    }
}

pub(crate) struct Updater {
    state: Mutex<UpdateState>,
    item: MenuItem<tauri::Wry>,
}

fn supports_inline(bundle: Option<BundleType>, has_appimage: bool) -> bool {
    match bundle {
        Some(BundleType::Msi | BundleType::Nsis | BundleType::App) => true,
        Some(BundleType::AppImage) => has_appimage,
        _ => false,
    }
}

fn eligible_version(newer: bool, prerelease: bool) -> bool {
    newer && !prerelease
}

fn stable_updater<R: tauri::Runtime>() -> tauri::plugin::TauriPlugin<R, tauri_plugin_updater::Config>
{
    tauri_plugin_updater::Builder::new()
        .default_version_comparator(|current, remote| {
            eligible_version(remote.version > current, !remote.version.pre.is_empty())
        })
        .build()
}

pub fn plugin() -> tauri::plugin::TauriPlugin<tauri::Wry, tauri_plugin_updater::Config> {
    stable_updater()
}

pub fn setup(app: &AppHandle, item: MenuItem<tauri::Wry>) {
    let configured = app
        .config()
        .plugins
        .0
        .get("updater")
        .and_then(|config| config.get("pubkey"))
        .and_then(serde_json::Value::as_str)
        .is_some_and(|key| !key.trim().is_empty());
    #[cfg(target_os = "linux")]
    let has_appimage = app.env().appimage.is_some();
    #[cfg(not(target_os = "linux"))]
    let has_appimage = false;
    let status = if !configured {
        Status::Disabled
    } else if supports_inline(tauri::utils::platform::bundle_type(), has_appimage) {
        Status::Idle
    } else {
        Status::Manual
    };

    let _ = item.set_text(status.tray_label());
    app.manage(Updater {
        state: Mutex::new(UpdateState {
            view: UpdateView {
                revision: 0,
                status,
                version: None,
                percent: None,
            },
            candidate: None,
            payload: None,
            panel_requested: false,
        }),
        item,
    });

    if status == Status::Idle {
        let app = app.clone();
        async_runtime::spawn(async move {
            tokio::time::sleep(Duration::from_secs(20)).await;
            loop {
                check(&app).await;
                tokio::time::sleep(Duration::from_secs(6 * 60 * 60)).await;
            }
        });
    }
}

fn publish(app: &AppHandle) {
    let handle = app.clone();
    let _ = app.run_on_main_thread(move || {
        let updater = handle.state::<Updater>();
        let view = updater.state.lock().unwrap().view.clone();
        let _ = updater.item.set_text(view.status.tray_label());
        let _ = handle.emit_to(MAIN_WINDOW, "update-status", view);
    });
}

pub fn tray_action(app: &AppHandle) {
    let updater = app.state::<Updater>();
    updater.state.lock().unwrap().panel_requested = true;
    crate::request_editor_update(app);
    let handle = app.clone();
    async_runtime::spawn(async move { check(&handle).await });
}

#[tauri::command]
pub fn update_status(state: tauri::State<'_, Updater>) -> UpdateView {
    state.state.lock().unwrap().view.clone()
}

#[tauri::command]
pub fn take_update_panel_request(state: tauri::State<'_, Updater>) -> bool {
    std::mem::take(&mut state.state.lock().unwrap().panel_requested)
}

#[tauri::command]
pub async fn check_for_update(app: AppHandle) {
    check(&app).await;
}

async fn check(app: &AppHandle) {
    let updater = app.state::<Updater>();
    {
        let mut state = updater.state.lock().unwrap();
        if !state.view.status.can_check() {
            return;
        }
        state.status(Status::Checking);
    }
    publish(app);

    let result = async {
        app.updater_builder()
            .timeout(CHECK_TIMEOUT)
            .build()?
            .check()
            .await
    };
    let result = tokio::time::timeout(CHECK_TIMEOUT, result).await;
    {
        let mut state = updater.state.lock().unwrap();
        match result {
            Ok(Ok(Some(update))) if update.download_url.scheme() == "https" => {
                state.view.version = Some(update.version.clone());
                state.candidate = Some(update);
                state.status(Status::Available);
            }
            Ok(Ok(Some(_))) => {
                eprintln!("FlashPad update check: expected an HTTPS package URL");
                state.status(Status::CheckFailed);
            }
            Ok(Ok(None)) => state.status(Status::Current),
            Ok(Err(error)) => {
                eprintln!("FlashPad update check: {error}");
                state.status(Status::CheckFailed);
            }
            Err(error) => {
                eprintln!("FlashPad update check: {error}");
                state.status(Status::CheckFailed);
            }
        }
    }
    publish(app);
}

#[tauri::command]
pub async fn download_update(app: AppHandle) -> Result<(), String> {
    let updater = app.state::<Updater>();
    let update = {
        let mut state = updater.state.lock().unwrap();
        if !state.view.status.can_download() {
            return Err("no update available to download".into());
        }
        let update = state.candidate.clone().ok_or("missing update candidate")?;
        state.status(Status::Downloading);
        update
    };
    publish(&app);

    let mut downloaded = 0_u64;
    let download = update.download(
        |size, total| {
            downloaded = downloaded.saturating_add(size as u64);
            if let Some(total) = total.filter(|total| *total > 0) {
                // Round to 5% to avoid sending an event per network chunk.
                let percent = (downloaded.saturating_mul(20) / total).min(20) as u8 * 5;
                let mut state = updater.state.lock().unwrap();
                if percent > state.view.percent.unwrap_or(0) {
                    state.view.percent = Some(percent);
                    state.view.revision += 1;
                    drop(state);
                    publish(&app);
                }
            }
        },
        || {},
    );
    let result = tokio::time::timeout(DOWNLOAD_TIMEOUT, download).await;
    {
        let mut state = updater.state.lock().unwrap();
        match result {
            Ok(Ok(bytes)) => {
                state.payload = Some(bytes);
                state.status(Status::Ready);
            }
            Ok(Err(error)) => {
                eprintln!("FlashPad update download: {error}");
                state.status(Status::DownloadFailed);
            }
            Err(error) => {
                eprintln!("FlashPad update download: {error}");
                state.status(Status::DownloadFailed);
            }
        }
    }
    publish(&app);
    Ok(())
}

#[tauri::command]
pub async fn install_update(app: AppHandle) -> Result<(), String> {
    let updater = app.state::<Updater>();
    let (update, bytes) = {
        let mut state = updater.state.lock().unwrap();
        if !state.view.status.can_install() {
            return Err("no verified update ready to install".into());
        }
        let update = state.candidate.clone().ok_or("missing update candidate")?;
        let bytes = state
            .payload
            .take()
            .ok_or("missing verified update payload")?;
        state.status(Status::Installing);
        (update, bytes)
    };
    publish(&app);
    window_layout::flush(&app);
    let install = async_runtime::spawn_blocking(move || {
        let result = update.install(&bytes);
        (bytes, result)
    });
    let mut state = match install.await {
        Ok((_, Ok(()))) => app.restart(),
        Ok((bytes, Err(error))) => {
            eprintln!("FlashPad update install: {error}");
            let mut state = updater.state.lock().unwrap();
            state.payload = Some(bytes);
            state
        }
        Err(error) => {
            eprintln!("FlashPad update installer task: {error}");
            let mut state = updater.state.lock().unwrap();
            state.status(Status::DownloadFailed);
            drop(state);
            publish(&app);
            return Ok(());
        }
    };
    state.status(Status::InstallFailed);
    drop(state);
    publish(&app);
    Ok(())
}

#[tauri::command]
pub fn open_update_release(app: AppHandle) -> Result<(), String> {
    app.opener()
        .open_url(RELEASES, None::<&str>)
        .map_err(|error| error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_newer_stable_versions_are_eligible() {
        assert!(eligible_version(true, false));
        assert!(!eligible_version(false, false));
        assert!(!eligible_version(true, true));
    }

    #[test]
    fn install_requires_verified_payload_state() {
        assert!(Status::Ready.can_install() && Status::InstallFailed.can_install());
        assert!(!Status::Available.can_install() && !Status::Downloading.can_install());
        assert!(!Status::Installing.can_install() && !Status::DownloadFailed.can_install());
        assert!(!Status::Ready.can_check() && !Status::Ready.can_download());
    }

    #[test]
    fn system_managed_packages_do_not_receive_an_appimage() {
        assert!(supports_inline(Some(BundleType::AppImage), true));
        assert!(!supports_inline(Some(BundleType::AppImage), false));
        assert!(!supports_inline(Some(BundleType::Deb), true));
        assert!(!supports_inline(Some(BundleType::Rpm), true));
        assert!(!supports_inline(None, false));
    }

    #[cfg(target_os = "linux")]
    #[test]
    #[ignore = "run via scripts/test-signed-update.sh to generate a disposable key"]
    fn signed_feed_checks_and_downloads_without_installing() {
        use serde_json::json;
        use std::{fs, io::Write, net::TcpListener, path::PathBuf, thread};
        use tauri::test::{mock_builder, mock_context, noop_assets};

        fn serve_once(body: Vec<u8>) -> String {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let address = listener.local_addr().unwrap();
            thread::spawn(move || {
                use std::io::{BufRead, BufReader};
                let (mut stream, _) = listener.accept().unwrap();
                stream
                    .set_read_timeout(Some(Duration::from_secs(2)))
                    .unwrap();
                let mut reader = BufReader::new(&mut stream);
                loop {
                    let mut line = String::new();
                    if reader.read_line(&mut line).unwrap() == 0 || line == "\r\n" {
                        break;
                    }
                }
                write!(
                    stream,
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                )
                .unwrap();
                stream.write_all(&body).unwrap();
            });
            format!("http://{address}")
        }

        let fixtures = PathBuf::from(std::env::var_os("FLASHPAD_UPDATE_FIXTURE").unwrap());
        let pubkey = fs::read_to_string(fixtures.join("test.key.pub")).unwrap();
        let signature = fs::read_to_string(fixtures.join("payload.sig")).unwrap();
        let payload = fs::read(fixtures.join("payload")).unwrap();
        let mut context = mock_context(noop_assets());
        context.config_mut().plugins.0.insert(
            "updater".to_owned(),
            json!({
                "pubkey": pubkey.trim(),
                "requireSignedVersion": true,
                "dangerousInsecureTransportProtocol": true,
            }),
        );
        let app = mock_builder()
            .plugin(stable_updater())
            .build(context)
            .unwrap();
        let build = |url: String| {
            app.updater_builder()
                .target("test-asset")
                .no_proxy()
                .timeout(Duration::from_secs(3))
                .endpoints(vec![url.parse().unwrap()])
                .unwrap()
                .build()
                .unwrap()
        };
        let feed = |version: &str, url: &str| {
            serve_once(
                serde_json::to_vec(&json!({
                    "version": version,
                    "platforms": { "test-asset": { "url": url, "signature": signature.trim() } }
                }))
                .unwrap(),
            )
        };

        async_runtime::block_on(async {
            let update = build(feed("9.0.0", &serve_once(payload.clone())))
                .check()
                .await
                .unwrap()
                .unwrap();
            assert_eq!(update.download(|_, _| {}, || {}).await.unwrap(), payload);

            let update = build(feed("9.0.0", &serve_once(b"corrupted bytes".to_vec())))
                .check()
                .await
                .unwrap()
                .unwrap();
            assert!(update.download(|_, _| {}, || {}).await.is_err());

            let update = build(feed("9.0.1", &serve_once(payload.clone())))
                .check()
                .await
                .unwrap()
                .unwrap();
            assert!(matches!(
                update.download(|_, _| {}, || {}).await,
                Err(tauri_plugin_updater::Error::SignedVersionMismatch { .. })
            ));

            assert!(build(feed(
                &app.package_info().version.to_string(),
                "https://example.test/unused"
            ))
            .check()
            .await
            .unwrap()
            .is_none());
            assert!(build(feed("9.0.0-rc.1", "https://example.test/unused"))
                .check()
                .await
                .unwrap()
                .is_none());

            let server = TcpListener::bind("127.0.0.1:0").unwrap();
            let address = server.local_addr().unwrap();
            drop(server);
            assert!(build(format!("http://{address}")).check().await.is_err());
        });
    }
}
