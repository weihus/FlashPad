use std::{
    fs::{self, File},
    io::{self, BufReader, Write},
    path::{Path, PathBuf},
    sync::Mutex,
    time::Duration,
};

use serde::{Deserialize, Serialize};
use tauri::{
    App, AppHandle, LogicalPosition, LogicalSize, Manager, Monitor, PhysicalSize, WebviewWindow,
    WebviewWindowBuilder, Window,
};

use crate::MAIN_WINDOW;

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Serialize)]
pub struct WindowSize {
    width: u32,
    height: u32,
}

impl WindowSize {
    fn from_physical(size: PhysicalSize<u32>, scale: f64) -> Self {
        let size = size.to_logical::<u32>(scale);
        Self {
            width: size.width,
            height: size.height,
        }
    }

    fn fit(self, monitor: Option<&Monitor>, minimum: LogicalSize<u32>) -> Self {
        let available = monitor
            .map(|monitor| Self::from_physical(monitor.work_area().size, monitor.scale_factor()));
        Self {
            width: self
                .width
                .min(available.map_or(u32::MAX, |size| size.width))
                .max(minimum.width),
            height: self
                .height
                .min(available.map_or(u32::MAX, |size| size.height))
                .max(minimum.height),
        }
    }

    fn logical(self) -> LogicalSize<u32> {
        LogicalSize::new(self.width, self.height)
    }
}

const DEFAULT_PRESETS: [WindowSize; 3] = [
    WindowSize {
        width: 460,
        height: 520,
    },
    WindowSize {
        width: 824,
        height: 528,
    },
    WindowSize {
        width: 1040,
        height: 680,
    },
];

#[derive(Clone, Copy, Deserialize, PartialEq, Serialize)]
#[serde(default)]
struct Settings {
    last_size: Option<WindowSize>,
    presets: [WindowSize; 3],
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            last_size: None,
            presets: DEFAULT_PRESETS,
        }
    }
}

struct Layout {
    path: Option<PathBuf>,
    minimum: LogicalSize<u32>,
    settings: Settings,
    written: Settings,
    save_scheduled: bool,
}

type LayoutState = Mutex<Layout>;

impl Layout {
    fn flush(&mut self) -> io::Result<()> {
        if self.settings != self.written {
            self.write(self.settings)?;
            self.written = self.settings;
        }
        Ok(())
    }

    fn write(&self, settings: Settings) -> io::Result<()> {
        let path = self
            .path
            .as_ref()
            .ok_or_else(|| io::Error::other("configuration directory unavailable"))?;
        let directory = path
            .parent()
            .expect("window settings have a parent directory");
        fs::create_dir_all(directory)?;
        let mut temp = tempfile::NamedTempFile::new_in(directory)?;
        serde_json::to_writer(temp.as_file_mut(), &settings)?;
        temp.as_file_mut().flush()?;
        temp.persist(path)?;
        Ok(())
    }
}

fn read_settings(path: Option<&Path>) -> Settings {
    let Some(path) = path else {
        return Settings::default();
    };
    match File::open(path)
        .and_then(|file| serde_json::from_reader(BufReader::new(file)).map_err(io::Error::from))
    {
        Ok(settings) => settings,
        Err(error) => {
            if error.kind() != io::ErrorKind::NotFound {
                eprintln!("FlashPad window settings: {error}");
            }
            Settings::default()
        }
    }
}

pub fn setup(app: &App) -> tauri::Result<()> {
    let path = app
        .path()
        .app_config_dir()
        .ok()
        .map(|dir| dir.join("window-layout.json"));
    let settings = read_settings(path.as_deref());
    let mut config = app
        .config()
        .app
        .windows
        .iter()
        .find(|window| window.label == MAIN_WINDOW)
        .expect("main window configuration")
        .clone();
    let minimum = LogicalSize::new(
        config.min_width.unwrap_or(1.0) as u32,
        config.min_height.unwrap_or(1.0) as u32,
    );
    if let Some(size) = settings.last_size {
        let monitor = app.primary_monitor().ok().flatten();
        let size = size.fit(monitor.as_ref(), minimum);
        config.width = f64::from(size.width);
        config.height = f64::from(size.height);
    }
    app.manage(Mutex::new(Layout {
        path,
        minimum,
        settings,
        written: settings,
        save_scheduled: false,
    }));
    WebviewWindowBuilder::from_config(app, &config)?.build()?;
    Ok(())
}

fn remember_size(app: &AppHandle, size: WindowSize) {
    let state = app.state::<LayoutState>();
    let mut layout = state.lock().unwrap();
    if size.width < layout.minimum.width
        || size.height < layout.minimum.height
        || layout.settings.last_size == Some(size)
    {
        return;
    }
    layout.settings.last_size = Some(size);
    if layout.save_scheduled {
        return;
    }
    layout.save_scheduled = true;
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        // Coalesce the stream of native events during a live resize.
        tokio::time::sleep(Duration::from_millis(350)).await;
        let state = app.state::<LayoutState>();
        let mut layout = state.lock().unwrap();
        layout.save_scheduled = false;
        if let Err(error) = layout.flush() {
            eprintln!("FlashPad window settings: {error}");
        }
    });
}

pub fn resized(window: &Window, size: PhysicalSize<u32>) {
    if window.is_visible().unwrap_or(false) && !window.is_minimized().unwrap_or(false) {
        if let Ok(scale) = window.scale_factor() {
            remember_size(window.app_handle(), WindowSize::from_physical(size, scale));
        }
    }
}

pub fn flush(app: &AppHandle) {
    if let Some(state) = app.try_state::<LayoutState>() {
        if let Err(error) = state.lock().unwrap().flush() {
            eprintln!("FlashPad window settings: {error}");
        }
    }
}

#[tauri::command]
pub fn window_presets(app: AppHandle) -> [WindowSize; 3] {
    app.state::<LayoutState>().lock().unwrap().settings.presets
}

#[tauri::command]
pub fn save_window_preset(window: WebviewWindow, slot: usize) -> Result<WindowSize, String> {
    let size = window
        .inner_size()
        .and_then(|size| Ok(WindowSize::from_physical(size, window.scale_factor()?)))
        .map_err(|error| error.to_string())?;
    let state = window.state::<LayoutState>();
    let mut layout = state.lock().unwrap();
    let mut settings = layout.settings;
    *settings
        .presets
        .get_mut(slot)
        .ok_or("invalid preset slot")? = size;
    settings.last_size = Some(size);
    layout.write(settings).map_err(|error| error.to_string())?;
    layout.settings = settings;
    layout.written = settings;
    Ok(size)
}

#[tauri::command]
pub fn apply_window_preset(window: WebviewWindow, slot: usize) -> Result<(), String> {
    let (size, minimum) = {
        let state = window.state::<LayoutState>();
        let layout = state.lock().unwrap();
        (
            *layout
                .settings
                .presets
                .get(slot)
                .ok_or("invalid preset slot")?,
            layout.minimum,
        )
    };
    let monitor = window.current_monitor().ok().flatten();
    let size = size.fit(monitor.as_ref(), minimum);
    window
        .set_size(size.logical())
        .map_err(|error| error.to_string())?;

    // Keep the pad near its current position and move it only as far as needed to fit.
    if let (Some(monitor), Ok(position)) = (monitor, window.outer_position()) {
        let area = monitor.work_area();
        let physical = size.logical().to_physical::<i32>(monitor.scale_factor());
        let right = area.position.x + (area.size.width as i32 - physical.width).max(0);
        let bottom = area.position.y + (area.size.height as i32 - physical.height).max(0);
        let x = position.x.clamp(area.position.x, right);
        let y = position.y.clamp(area.position.y, bottom);
        if x != position.x || y != position.y {
            let _ = window.set_position(tauri::PhysicalPosition::new(x, y));
        }
    }
    remember_size(window.app_handle(), size);
    Ok(())
}

// Tao's resize-drag API is unavailable on macOS. The webview keeps mouse capture
// and sends motion relative to the original frame, keeping the opposite edge fixed.
#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ResizeBounds {
    x: f64,
    y: f64,
    width: f64,
    height: f64,
    min_width: u32,
    min_height: u32,
}

#[tauri::command]
pub fn window_resize_bounds(window: WebviewWindow) -> tauri::Result<ResizeBounds> {
    let scale = window.scale_factor()?;
    let position = window.outer_position()?.to_logical::<f64>(scale);
    let size = window.inner_size()?.to_logical::<f64>(scale);
    let minimum = window.state::<LayoutState>().lock().unwrap().minimum;
    Ok(ResizeBounds {
        x: position.x,
        y: position.y,
        width: size.width,
        height: size.height,
        min_width: minimum.width,
        min_height: minimum.height,
    })
}

#[tauri::command]
pub fn set_window_resize_bounds(window: WebviewWindow, bounds: ResizeBounds) -> tauri::Result<()> {
    window.set_size(LogicalSize::new(bounds.width, bounds.height))?;
    window.set_position(LogicalPosition::new(bounds.x, bounds.y))
}
