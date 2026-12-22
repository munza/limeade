//! Starts the app. Everything else is in the library.

use std::process::ExitCode;

use colima_gui::{
    actions, assets::AppAssets, layout, saved::Saved, settings::Settings, shell::Shell,
    source::Source, when,
};
use engine::{Config, Engine, HostEnv};
use gpui_kit::{
    AppContext, Bounds, QuitMode, TaskExt, TitlebarOptions, WindowBounds, WindowOptions, point, px,
    size,
};

fn main() -> ExitCode {
    when::find_time_zone();
    tracing_subscriber::fmt()
        .with_writer(std::io::stderr)
        .with_max_level(tracing::Level::WARN)
        .init();
    let env = HostEnv::from_process();
    // A broken config must not keep the app from opening. It says what is wrong instead.
    let (engine, mut notice) = match Engine::discover() {
        Ok(engine) => (Ok(engine), None),
        Err(error) => {
            let fix = error.fix.clone().unwrap_or_default();
            (
                Engine::new(&Config::default(), &env),
                Some(format!("{error}. {fix}")),
            )
        }
    };
    let settings = Settings::load(&Config::path(&env)).unwrap_or_else(|error| {
        let path = Config::path(&env);
        notice.get_or_insert_with(|| {
            format!(
                "A setting could not be read: {error}. Correct {}",
                path.display()
            )
        });
        Settings::default()
    });
    let saved_path = Config::path(&env).with_file_name("state.toml");
    let saved = Saved::load(&saved_path);
    let profile = saved.profile.as_deref().unwrap_or("default");
    let source = engine
        .map_err(|error| error.to_string())
        .and_then(|engine| Source::live(engine, profile).map_err(|error| error.to_string()));
    let source = match source {
        Ok(source) => source,
        Err(error) => {
            tracing::error!(%error, "could not start");
            return ExitCode::FAILURE;
        }
    };
    gpui_kit::application()
        .with_assets(AppAssets)
        .with_quit_mode(QuitMode::LastWindowClosed)
        .run(move |cx| {
            gpui_kit::init(cx);
            actions::init(cx);
            cx.set_global(settings);
            // The screen it was on may be gone.
            let bounds = saved
                .window
                .map(|saved| {
                    Bounds::new(
                        point(px(saved.x), px(saved.y)),
                        size(px(saved.width), px(saved.height)),
                    )
                })
                .filter(|bounds| {
                    cx.displays()
                        .iter()
                        .any(|display| display.bounds().intersects(bounds))
                })
                .unwrap_or_else(|| Bounds::centered(None, size(px(1200.), px(760.)), cx));
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                window_min_size: Some(size(px(620.), px(400.))),
                titlebar: Some(TitlebarOptions {
                    title: Some("Colima".into()),
                    appears_transparent: true,
                    traffic_light_position: Some(point(px(14.), px((layout::BAR - 12.) / 2.))),
                }),
                app_owns_titlebar_drag: true,
                ..WindowOptions::default()
            };
            gpui_kit::open_window(options, cx, move |window, cx| {
                cx.new(|cx| Shell::new(source, saved, Some(saved_path), notice, window, cx))
            })
            .detach_and_log_err(cx);
            cx.activate(true);
        });
    ExitCode::SUCCESS
}
