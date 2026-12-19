#![windows_subsystem = "windows"]

use gpui::*;
use popit::{
    config,
    ui::{Launcher, Signal},
    win,
};

fn main() {
    // With no console, a panic would vanish and Popit would just not open.
    std::panic::set_hook(Box::new(|info| {
        win::show_error(&format!("Popit crashed: {info}"));
    }));
    let args: Vec<String> = std::env::args().collect();
    let start = if args.iter().any(|a| a == win::BACKGROUND_ARG) {
        win::Start::Hidden
    } else {
        win::Start::Shown
    };
    let after_update = args
        .iter()
        .position(|a| a == win::AFTER_UPDATE_ARG)
        .and_then(|i| args.get(i + 1)?.parse().ok());
    let toggle = match win::claim_instance(start, after_update) {
        Ok(win::Claim::Owner(toggle)) => toggle,
        Ok(win::Claim::AlreadyRunning) => return,
        Err(e) => {
            win::show_error(&format!("Popit could not start: {e}"));
            return;
        }
    };
    let config_path = config::default_path().expect("Windows always has %APPDATA%");

    gpui_platform::application().run(move |cx: &mut App| {
        let (tx, rx) = futures::channel::mpsc::unbounded();
        let radial_tx = tx.clone();
        let radial_error = win::listen_radial_hotkey(move || {
            let _ = radial_tx.unbounded_send(Signal::Radial);
        })
        .err();
        std::thread::spawn(move || {
            loop {
                toggle.wait();
                if tx.unbounded_send(Signal::Toggle).is_err() {
                    break;
                }
            }
        });
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                point(px(0.), px(0.)),
                size(px(200.), px(100.)),
            ))),
            titlebar: None,
            focus: false,
            show: false,
            kind: WindowKind::PopUp,
            is_movable: false,
            is_resizable: false,
            is_minimizable: false,
            window_background: WindowBackgroundAppearance::Transparent,
            ..Default::default()
        };
        let open = cx.open_window(options, |window, cx| {
            cx.new(|cx| Launcher::new(config_path, radial_error, window, cx))
        });
        cx.spawn(async move |cx: &mut AsyncApp| {
            let window = open.await.expect("failed to open the drawer window");
            window
                .update(cx, |launcher, window, cx| {
                    // gpui quits when its last window closes, so Alt+F4 hides instead.
                    let entity = cx.entity().downgrade();
                    window.on_window_should_close(cx, move |_, cx| {
                        entity.update(cx, |launcher, cx| launcher.hide(cx)).ok();
                        false
                    });
                    launcher.listen(rx, window, cx);
                    launcher.watch_for_updates(cx);
                    if start == win::Start::Shown {
                        launcher.toggle(window, cx);
                    }
                })
                .ok();
        })
        .detach();
    });
}
