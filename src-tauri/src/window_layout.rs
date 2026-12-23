use std::{
    fs::{self, File},
    io::{self, BufReader, Write},
    path::{Path, PathBuf},
    sync::Mutex,
    time::Duration,
};

use serde::{Deserialize, Serialize};
use tauri::{
    App, AppHandle, LogicalPosition, LogicalSize, Manager, Monitor, PhysicalPosition, PhysicalSize,
    WebviewWindow, WebviewWindowBuilder, Window,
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

    fn fit(self, area: Option<WorkArea>, minimum: LogicalSize<u32>) -> Self {
        let available = area.map(|area| area.size.to_logical::<u32>(area.units_per_logical));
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

// Windows has a physical virtual desktop; other desktop backends position
// windows in logical desktop coordinates, even across differently scaled screens.
fn desktop_to_physical_scale(scale: f64) -> f64 {
    if cfg!(target_os = "windows") {
        1.0
    } else {
        scale
    }
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
struct WindowPosition {
    x: i32,
    y: i32,
}

impl WindowPosition {
    fn from_physical(position: PhysicalPosition<i32>, scale: f64) -> Self {
        let position = position.to_logical::<i32>(desktop_to_physical_scale(scale));
        Self {
            x: position.x,
            y: position.y,
        }
    }

    fn set(self, window: &WebviewWindow) -> tauri::Result<()> {
        if cfg!(target_os = "windows") {
            window.set_position(PhysicalPosition::new(self.x, self.y))
        } else {
            window.set_position(LogicalPosition::new(self.x, self.y))
        }
    }
}

#[derive(Clone, Copy)]
struct WorkArea {
    origin: WindowPosition,
    size: PhysicalSize<u32>,
    units_per_logical: f64,
}

impl From<&Monitor> for WorkArea {
    fn from(monitor: &Monitor) -> Self {
        let area = monitor.work_area();
        let scale = monitor.scale_factor();
        let desktop_scale = desktop_to_physical_scale(scale);
        let size = area.size.to_logical::<u32>(desktop_scale);
        Self {
            origin: WindowPosition::from_physical(area.position, scale),
            size: PhysicalSize::new(size.width, size.height),
            units_per_logical: scale / desktop_scale,
        }
    }
}

impl WorkArea {
    fn contains(self, point: WindowPosition) -> bool {
        let x = i64::from(point.x) - i64::from(self.origin.x);
        let y = i64::from(point.y) - i64::from(self.origin.y);
        (0..i64::from(self.size.width)).contains(&x)
            && (0..i64::from(self.size.height)).contains(&y)
    }

    fn place(self, size: WindowSize, preferred: Option<WindowPosition>) -> WindowPosition {
        let size = size.logical().to_physical::<u32>(self.units_per_logical);
        let dx = self.size.width.saturating_sub(size.width);
        let dy = self.size.height.saturating_sub(size.height);
        let coordinate = |origin: i32, space: u32, preferred: Option<i32>| {
            let origin = i64::from(origin);
            let end = (origin + i64::from(space)).min(i64::from(i32::MAX));
            preferred.map_or(origin + (end - origin) / 2, |point| {
                i64::from(point).clamp(origin, end)
            }) as i32
        };
        WindowPosition {
            x: coordinate(self.origin.x, dx, preferred.map(|point| point.x)),
            y: coordinate(self.origin.y, dy, preferred.map(|point| point.y)),
        }
    }
}

fn placement(
    size: WindowSize,
    position: Option<WindowPosition>,
    minimum: LogicalSize<u32>,
    areas: &[WorkArea],
    primary: Option<WorkArea>,
) -> (WindowSize, Option<WindowPosition>) {
    let saved_area = position.and_then(|point| {
        areas
            .iter()
            .copied()
            .chain(primary)
            .find(|area| area.contains(point))
    });
    let area = saved_area.or(primary).or_else(|| areas.first().copied());
    let size = size.fit(area, minimum);
    let position = area.map(|area| area.place(size, position.filter(|_| saved_area.is_some())));
    (size, position)
}

fn workspaces(app: &AppHandle) -> (Vec<WorkArea>, Option<WorkArea>) {
    let monitors = app.available_monitors().unwrap_or_default();
    let primary = app
        .primary_monitor()
        .ok()
        .flatten()
        .as_ref()
        .map(WorkArea::from);
    (monitors.iter().map(WorkArea::from).collect(), primary)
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
    last_position: Option<WindowPosition>,
    presets: [WindowSize; 3],
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            last_size: None,
            last_position: None,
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
    position_supported: bool,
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
    let size = settings.last_size.unwrap_or(WindowSize {
        width: config.width as u32,
        height: config.height as u32,
    });
    let (areas, primary) = workspaces(app.handle());
    let (size, _) = placement(size, settings.last_position, minimum, &areas, primary);
    config.width = f64::from(size.width);
    config.height = f64::from(size.height);
    app.manage(Mutex::new(Layout {
        path,
        minimum,
        settings,
        written: settings,
        save_scheduled: false,
        position_supported: true,
    }));
    WebviewWindowBuilder::from_config(app, &config)?.build()?;
    Ok(())
}

#[cfg(target_os = "linux")]
fn configure_positioning(window: &WebviewWindow) {
    use gtk::prelude::*;
    // Wayland has no global position API for top-level windows. Don't replace a
    // saved X11 position with the compositor's synthetic (0, 0) coordinates.
    let supported = window.gtk_window().ok().is_some_and(|native| {
        if native.display().type_().name() == "GdkWaylandDisplay" {
            return false;
        }
        // For an undecorated GTK window, use the same coordinates for reporting
        // and moving it, without the client-side shadow offset.
        native.set_gravity(gtk::gdk::Gravity::Static);
        true
    });
    window
        .state::<LayoutState>()
        .lock()
        .unwrap()
        .position_supported = supported;
}

#[cfg(not(target_os = "linux"))]
fn configure_positioning(_: &WebviewWindow) {}

fn remember(app: &AppHandle, size: Option<WindowSize>, position: Option<WindowPosition>) {
    let state = app.state::<LayoutState>();
    let mut layout = state.lock().unwrap();
    let before = layout.settings;
    if let Some(size) = size
        .filter(|size| size.width >= layout.minimum.width && size.height >= layout.minimum.height)
    {
        layout.settings.last_size = Some(size);
    }
    if let Some(position) = position.filter(|_| layout.position_supported) {
        layout.settings.last_position = Some(position);
    }
    if layout.settings == before {
        return;
    }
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

pub fn geometry_changed(
    window: &Window,
    size: Option<PhysicalSize<u32>>,
    position: Option<PhysicalPosition<i32>>,
) {
    if !window.is_visible().unwrap_or(false) || window.is_minimized().unwrap_or(true) {
        return;
    }
    if let Ok(scale) = window.scale_factor() {
        let size = size
            .or_else(|| window.inner_size().ok())
            .map(|size| WindowSize::from_physical(size, scale));
        let position = position
            .or_else(|| window.outer_position().ok())
            .map(|position| WindowPosition::from_physical(position, scale));
        remember(window.app_handle(), size, position);
    }
}

pub fn restore(window: &WebviewWindow) -> tauri::Result<()> {
    configure_positioning(window);
    let (size, position, minimum, position_supported) = {
        let state = window.state::<LayoutState>();
        let layout = state.lock().unwrap();
        (
            layout.settings.last_size,
            layout.settings.last_position,
            layout.minimum,
            layout.position_supported,
        )
    };
    let scale = window.scale_factor()?;
    let current = WindowSize::from_physical(window.inner_size()?, scale);
    let (areas, primary) = workspaces(window.app_handle());
    let (size, position) = placement(
        size.unwrap_or(current),
        position.filter(|_| position_supported),
        minimum,
        &areas,
        primary,
    );
    if let Some(position) = position.filter(|_| position_supported) {
        let current_position = window
            .outer_position()
            .ok()
            .map(|position| WindowPosition::from_physical(position, scale));
        if current_position != Some(position) {
            position.set(window)?;
        }
    }
    if size != current {
        window.set_size(size.logical())?;
    }
    Ok(())
}

// Snapshot while the editor is still visible, then synchronously commit pending
// events. A hidden/minimized editor must not replace the last real geometry.
pub fn save(app: &AppHandle) {
    if let Some(window) = app.get_webview_window(MAIN_WINDOW) {
        geometry_changed(&window.as_ref().window(), None, None);
    }
    flush(app);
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
    let area = window
        .current_monitor()
        .ok()
        .flatten()
        .as_ref()
        .map(WorkArea::from);
    let size = size.fit(area, minimum);
    window
        .set_size(size.logical())
        .map_err(|error| error.to_string())?;

    // Keep the pad near its current position and move it only as far as needed to fit.
    if let (Some(area), Ok(position), Ok(scale)) =
        (area, window.outer_position(), window.scale_factor())
    {
        let position = WindowPosition::from_physical(position, scale);
        let fitted = area.place(size, Some(position));
        if fitted != position {
            let _ = fitted.set(&window);
        }
    }
    remember(window.app_handle(), Some(size), None);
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

#[cfg(test)]
mod tests {
    use super::*;

    const MINIMUM: LogicalSize<u32> = LogicalSize::new(380, 260);
    const SIZE: WindowSize = WindowSize {
        width: 612,
        height: 476,
    };

    fn area(x: i32, y: i32, width: u32, height: u32, units_per_logical: f64) -> WorkArea {
        WorkArea {
            origin: WindowPosition { x, y },
            size: PhysicalSize::new(width, height),
            units_per_logical,
        }
    }

    #[test]
    fn restores_geometry_on_a_secondary_display_with_negative_coordinates() {
        let primary = area(0, 0, 1360, 760, 1.0);
        let secondary = area(-1920, -200, 1920, 1080, 1.0);
        let position = WindowPosition { x: -1475, y: -100 };
        assert_eq!(
            placement(
                SIZE,
                Some(position),
                MINIMUM,
                &[primary, secondary],
                Some(primary)
            ),
            (SIZE, Some(position))
        );
    }

    #[test]
    fn centers_on_primary_when_saved_display_is_gone() {
        let primary = area(0, 40, 1200, 760, 1.0);
        let position = WindowPosition { x: -1500, y: 200 };
        assert_eq!(
            placement(SIZE, Some(position), MINIMUM, &[primary], Some(primary)),
            (SIZE, Some(WindowPosition { x: 294, y: 182 }))
        );
    }

    #[test]
    fn fits_within_the_scaled_work_area() {
        let work_area = area(1920, 30, 1600, 900, 2.0);
        let size = WindowSize {
            width: 900,
            height: 410,
        };
        let position = WindowPosition { x: 3340, y: 500 };
        assert_eq!(
            placement(size, Some(position), MINIMUM, &[work_area], None),
            (
                WindowSize {
                    width: 800,
                    height: 410
                },
                Some(WindowPosition { x: 1920, y: 110 })
            )
        );
    }

    #[test]
    fn retains_existing_size_and_custom_presets_when_loading_old_settings() {
        let settings: Settings = serde_json::from_str(r#"{
            "last_size": {"width": 612, "height": 476},
            "presets": [{"width": 620, "height": 520}, {"width": 824, "height": 528}, {"width": 1040, "height": 680}]
        }"#).unwrap();
        assert_eq!(settings.last_size, Some(SIZE));
        assert_eq!(settings.last_position, None);
        assert_eq!(settings.presets[0].width, 620);
    }

    #[test]
    fn round_trips_size_and_position_on_disk() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("window-layout.json");
        let settings = Settings {
            last_size: Some(SIZE),
            last_position: Some(WindowPosition { x: -300, y: 180 }),
            ..Settings::default()
        };
        let mut state = Layout {
            path: Some(path.clone()),
            minimum: MINIMUM,
            settings,
            written: Settings::default(),
            save_scheduled: false,
            position_supported: true,
        };
        state.flush().unwrap();
        assert!(read_settings(Some(&path)) == settings);
    }
}
