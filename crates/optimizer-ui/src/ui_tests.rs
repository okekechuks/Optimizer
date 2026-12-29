//! Headless tests of the window: the real `ui/app.slint` on Slint's testing
//! backend, with no display and mocked time. The tests that need the service
//! client's own functions are in `service_client.rs`.
//!
//! The build has no element debug info, which the backend's `ElementHandle`
//! needs, so the window is read through its accessibility tree, as a screen
//! reader reads it.

use std::cell::{Cell, RefCell};
use std::ops::ControlFlow;
use std::rc::Rc;
use std::time::Duration;

use i_slint_backend_testing::{AccessibleRole, mock_elapsed_time};
use i_slint_core::accessibility::AccessibleStringProperty;
use i_slint_core::item_rendering::RenderText;
use i_slint_core::item_tree::ItemRc;
use i_slint_core::items::{ComplexText, SimpleText};
use i_slint_core::window::WindowInner;
use optimizer_core::protocol::Command;
use slint::platform::{Key, PointerEventButton, WindowEvent};
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};

use crate::settings::UiSettings;
use crate::{MainWindow, MetricView, SystemStats, window};

/// A window on the testing backend. Slint's platform is per thread, so this
/// is called once in each test.
pub fn main_window() -> MainWindow {
    i_slint_backend_testing::init_no_event_loop();
    MainWindow::new().expect("a window on the testing backend")
}

/// Runs the change handlers and creates what new property values show.
fn settle() {
    mock_elapsed_time(Duration::from_millis(10));
}

/// Every item of the window as it is now, in the order of the markup.
fn items(ui: &MainWindow) -> Vec<ItemRc> {
    settle();
    let root = ItemRc::new_root(WindowInner::from_pub(ui.window()).component());
    let mut found = Vec::new();
    root.visit_descendants(|item| {
        found.push(item.clone());
        ControlFlow::<()>::Continue(())
    });
    found
}

pub fn property(item: &ItemRc, what: AccessibleStringProperty) -> String {
    item.accessible_string_property(what)
        .map(|value| value.to_string())
        .unwrap_or_default()
}

fn with_role(ui: &MainWindow, role: AccessibleRole) -> Vec<ItemRc> {
    items(ui)
        .into_iter()
        .filter(|item| item.accessible_role() == role)
        .collect()
}

/// The controls with this role and label, in the order of the markup.
pub fn controls(ui: &MainWindow, role: AccessibleRole, label: &str) -> Vec<ItemRc> {
    with_role(ui, role)
        .into_iter()
        .filter(|item| property(item, AccessibleStringProperty::Label) == label)
        .collect()
}

/// The only control with this role and label.
pub fn control(ui: &MainWindow, role: AccessibleRole, label: &str) -> ItemRc {
    let mut found = controls(ui, role, label);
    assert_eq!(found.len(), 1, "{role:?} {label:?} on screen");
    found.remove(0)
}

/// The texts on screen, in the order of the markup.
fn texts(ui: &MainWindow) -> Vec<String> {
    with_role(ui, AccessibleRole::Text)
        .iter()
        .map(|item| property(item, AccessibleStringProperty::Label))
        .collect()
}

/// Whether one text on screen is exactly `text`.
pub fn shows(ui: &MainWindow, text: &str) -> bool {
    texts(ui).iter().any(|shown| shown == text)
}

/// A left click in the middle of `item`. A disabled control ignores it.
pub fn click(ui: &MainWindow, item: &ItemRc) {
    let centre = item.map_to_window(item.geometry().center());
    let position = slint::LogicalPosition::new(centre.x, centre.y);
    let button = PointerEventButton::Left;
    let target = ui.window();
    target.dispatch_event(WindowEvent::PointerMoved { position });
    target.dispatch_event(WindowEvent::PointerPressed { position, button });
    mock_elapsed_time(Duration::from_millis(50));
    target.dispatch_event(WindowEvent::PointerReleased { position, button });
    settle();
}

/// Presses and releases `key`, which goes to whatever has the keyboard focus.
pub fn press(ui: &MainWindow, key: impl Into<SharedString>) {
    let text = key.into();
    let target = ui.window();
    target.dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
    target.dispatch_event(WindowEvent::KeyReleased { text });
    settle();
}

/// Presses Tab until `item` has the keyboard focus.
pub fn tab_to(ui: &MainWindow, item: &ItemRc) {
    for _ in 0..50 {
        press(ui, Key::Tab);
        let focused = WindowInner::from_pub(ui.window())
            .focus_item
            .borrow()
            .upgrade();
        if focused.as_ref() == Some(item) {
            return;
        }
    }
    panic!("Tab never reached the control");
}

/// `main`'s session callbacks, with the commands kept here instead of sent to
/// a service.
pub fn recording(ui: &MainWindow, settings: UiSettings) -> Rc<RefCell<Vec<Command>>> {
    let sent = Rc::new(RefCell::new(Vec::new()));
    let sink = sent.clone();
    crate::wire_session_requests(ui, Rc::new(RefCell::new(settings)), move |command| {
        sink.borrow_mut().push(command)
    });
    sent
}

fn colour(item: &ItemRc) -> slint::Brush {
    match item.downcast::<SimpleText>() {
        Some(text) => <SimpleText as RenderText>::color(text.as_pin_ref()),
        None => {
            let text = item.downcast::<ComplexText>().expect("a Text element");
            <ComplexText as RenderText>::color(text.as_pin_ref())
        }
    }
}

/// Every switch on screen: its title, whether it can be changed and whether
/// it is on.
fn switches(ui: &MainWindow) -> Vec<(String, bool, bool)> {
    with_role(ui, AccessibleRole::Checkbox)
        .iter()
        .map(|item| {
            (
                property(item, AccessibleStringProperty::Label),
                property(item, AccessibleStringProperty::Enabled) == "true",
                property(item, AccessibleStringProperty::Checked) == "true",
            )
        })
        .collect()
}

/// GO-038: the three category cards hold these switches and no others, and
/// every one can be changed (the owner re-enabled the last four on 27
/// December 2026).
#[test]
fn the_home_screen_has_exactly_these_switches() {
    let ui = main_window();
    // Title, enabled, on: as the window starts.
    let expected: [&[(&str, bool, bool)]; 3] = [
        &[
            ("Game-only internet isolation", true, false),
            ("Disable Nagle packet delay", true, false),
            ("Wi-Fi max performance while plugged in", true, false),
        ],
        &[
            ("Hold Windows & app updates", true, true),
            ("Throttle idle apps (EcoQoS)", true, true),
            ("Improve input delay", true, false),
        ],
        &[
            ("High Performance power plan", true, false),
            ("Force High-Performance GPU", true, false),
            ("Keep hard disks spinning during play", true, false),
        ],
    ];
    for (category, wanted) in (0..).zip(expected) {
        ui.set_selected_category(category);
        let found = switches(&ui);
        let found: Vec<(&str, bool, bool)> = found
            .iter()
            .map(|(title, enabled, on)| (title.as_str(), *enabled, *on))
            .collect();
        assert_eq!(found, wanted);
    }
}

/// GO-061: the category cards and their switches work from the keyboard
/// alone. Tab reaches each card, Enter or Space opens it, and Space or Enter
/// turns a switch on and off.
#[test]
fn the_cards_and_switches_work_from_the_keyboard() {
    let ui = main_window();
    for (category, card, key) in [
        (1, "Background Processes", Key::Return.into()),
        (2, "Hardware Optimisation", SharedString::from(" ")),
        (0, "Network Optimisation", Key::Return.into()),
    ] {
        let item = control(&ui, AccessibleRole::Button, card);
        assert_eq!(property(&item, AccessibleStringProperty::Expanded), "false");
        tab_to(&ui, &item);
        press(&ui, key);
        assert_eq!(ui.get_selected_category(), category, "{card}");
        let item = control(&ui, AccessibleRole::Button, card);
        assert_eq!(
            property(&item, AccessibleStringProperty::Expanded),
            "true",
            "{card}"
        );
    }
    let title = "Disable Nagle packet delay";
    let checked = |ui: &MainWindow| {
        property(
            &control(ui, AccessibleRole::Checkbox, title),
            AccessibleStringProperty::Checked,
        )
    };
    tab_to(&ui, &control(&ui, AccessibleRole::Checkbox, title));
    press(&ui, " ");
    assert_eq!(checked(&ui), "true");
    press(&ui, Key::Return);
    assert_eq!(checked(&ui), "false");
}

/// ADR-026, ADR-040, ADR-042: each re-enabled switch turns on with a click
/// and Start carries it to the service.
#[test]
fn the_re_enabled_switches_are_sent_with_start() {
    let ui = main_window();
    let sent = recording(&ui, UiSettings::default());
    ui.set_service_connected(true);
    for (category, title) in [
        (0, "Disable Nagle packet delay"),
        (0, "Wi-Fi max performance while plugged in"),
        (2, "Force High-Performance GPU"),
        (2, "Keep hard disks spinning during play"),
        (1, "Improve input delay"),
    ] {
        ui.set_selected_category(category);
        click(&ui, &control(&ui, AccessibleRole::Checkbox, title));
        let switch = control(&ui, AccessibleRole::Checkbox, title);
        let checked = property(&switch, AccessibleStringProperty::Checked);
        assert_eq!(checked, "true", "{title}");
    }
    click(
        &ui,
        &control(&ui, AccessibleRole::Button, "START OPTIMISATION"),
    );
    assert_eq!(
        sent.take(),
        vec![Command::StartSession {
            throttle_background: true,
            high_performance_power: false,
            block_network: false,
            keep_online: Vec::new(),
            hold_updates: true,
            disable_nagle: true,
            wifi_max_performance: true,
            gpu_high_performance: true,
            keep_disks_spinning: true,
            trim_background_memory: true,
        }]
    );
}

/// GO-045, ADR-041: without isolation Start is sent at once, with no list to
/// look at. It carries the switches as they are set, and the keep-online list
/// only when something is cut off.
#[test]
fn without_isolation_start_is_sent_at_once() {
    let ui = main_window();
    let sent = recording(
        &ui,
        UiSettings {
            keep_online: vec!["brave.exe".into()],
            ..UiSettings::default()
        },
    );
    ui.set_service_connected(true);
    for (hold_updates, keep_online) in [(true, vec!["brave.exe".to_owned()]), (false, vec![])] {
        ui.set_bg_pause_updates(hold_updates);
        click(
            &ui,
            &control(&ui, AccessibleRole::Button, "START OPTIMISATION"),
        );
        assert_eq!(
            sent.take(),
            vec![Command::StartSession {
                throttle_background: true,
                high_performance_power: false,
                block_network: false,
                keep_online,
                hold_updates,
                disable_nagle: false,
                wifi_max_performance: false,
                gpu_high_performance: false,
                keep_disks_spinning: false,
                trim_background_memory: false,
            }]
        );
        assert!(!ui.get_show_offline());
    }
    // Each switch clicked, so that each option is sent the other way too.
    for (category, title) in [
        (1, "Hold Windows & app updates"),
        (1, "Throttle idle apps (EcoQoS)"),
        (2, "High Performance power plan"),
    ] {
        ui.set_selected_category(category);
        click(&ui, &control(&ui, AccessibleRole::Checkbox, title));
    }
    click(
        &ui,
        &control(&ui, AccessibleRole::Button, "START OPTIMISATION"),
    );
    assert_eq!(
        sent.take(),
        vec![Command::StartSession {
            throttle_background: false,
            high_performance_power: true,
            block_network: false,
            keep_online: vec!["brave.exe".into()],
            hold_updates: true,
            disable_nagle: false,
            wifi_max_performance: false,
            gpu_high_performance: false,
            keep_disks_spinning: false,
            trim_background_memory: false,
        }]
    );
}

/// GO-045: a click on an app in the picker ticks it, adding is offered only
/// with a tick, and closing the picker forgets the ticks.
#[test]
fn an_app_is_ticked_in_the_picker_before_it_can_be_added() {
    let ui = main_window();
    crate::wire_app_list(&ui);
    let apps: Vec<crate::AppRow> = ["Browser", "Music"]
        .map(|name| crate::AppRow {
            name: name.into(),
            executable: format!("{}.exe", name.to_lowercase()).into(),
            ..Default::default()
        })
        .into();
    ui.set_apps(ModelRc::new(VecModel::from(apps)));
    ui.set_apps_open(true);
    let add = || control(&ui, AccessibleRole::Button, "Add selected");
    let enabled = AccessibleStringProperty::Enabled;
    let checked = AccessibleStringProperty::Checked;
    assert_eq!(property(&add(), enabled), "false");

    for (ticked, offered) in [("true", "true"), ("false", "false")] {
        click(&ui, &control(&ui, AccessibleRole::Checkbox, "Music"));
        let music = control(&ui, AccessibleRole::Checkbox, "Music");
        assert_eq!(property(&music, checked), ticked);
        assert_eq!(property(&add(), enabled), offered);
    }
    click(&ui, &control(&ui, AccessibleRole::Checkbox, "Browser"));
    assert_eq!(crate::selected_apps(&ui), ["browser.exe"]);

    click(&ui, &control(&ui, AccessibleRole::Button, "Cancel"));
    assert!(!ui.get_apps_open());
    assert!(crate::selected_apps(&ui).is_empty());
    assert!(controls(&ui, AccessibleRole::Checkbox, "Browser").is_empty());
}

/// GO-056: telemetry is asked for only while the window is shown and not
/// minimised.
#[test]
fn nothing_is_sampled_while_the_window_is_hidden_or_minimised() {
    let ui = main_window();
    window::hide_on_close(&ui);
    let samples = Rc::new(Cell::new(0));
    ui.on_sample_telemetry({
        let samples = samples.clone();
        move || samples.set(samples.get() + 1)
    });
    // The samples asked for in ten seconds: the timer ticks every two.
    let in_ten_seconds = || {
        let before = samples.get();
        for _ in 0..5 {
            mock_elapsed_time(Duration::from_secs(2));
        }
        samples.get() - before
    };

    // Started to the tray: never shown.
    assert_eq!(in_ten_seconds(), 0, "never shown");
    window::show(&ui).unwrap();
    settle();
    assert_eq!(in_ten_seconds(), 5, "shown");

    ui.window().set_minimized(true);
    settle();
    assert_eq!(in_ten_seconds(), 0, "minimised");
    // Back from minimised: one sample at once, then the timer again.
    let before = samples.get();
    ui.window().set_minimized(false);
    settle();
    assert_eq!(samples.get(), before + 1, "restored");
    assert_eq!(in_ten_seconds(), 5, "restored");

    // The X button.
    ui.window().dispatch_event(WindowEvent::CloseRequested);
    settle();
    assert!(!ui.window().is_visible(), "closed");
    assert_eq!(in_ten_seconds(), 0, "closed");
}

/// M5: each card shows its own figures: a missing sensor as N/A and No
/// sensor, and an old figure with its age, dimmed.
#[test]
fn the_cards_show_no_sensor_and_stale_figures() {
    let ui = main_window();
    let tile = |value: &str, sub: &str, usage_text: &str, stale| MetricView {
        value: value.into(),
        sub: sub.into(),
        usage: 40,
        usage_text: usage_text.into(),
        stale,
    };
    ui.set_stats(SystemStats {
        cpu: tile("N/A", "No sensor", "12% usage", false),
        gpu: tile("61°C", "Temp", "Last read 3s ago", true),
        ram: tile("12.0 GB", "Used", "75% usage", false),
    });

    let found = texts(&ui);
    for card in [
        ["CPU", "N/A", "No sensor", "12% usage"],
        ["GPU", "61°C", "Temp", "Last read 3s ago"],
        ["RAM", "12.0 GB", "Used", "75% usage"],
    ] {
        assert!(
            found.windows(4).any(|shown| shown == card),
            "{card:?} in {found:?}"
        );
    }
    // The old figure has the colour of the small print; a current one does
    // not.
    let colour_of = |text: &str| colour(&control(&ui, AccessibleRole::Text, text));
    assert_eq!(colour_of("61°C"), colour_of("Temp"));
    assert_ne!(colour_of("12.0 GB"), colour_of("Used"));
}

/// GO-034: nothing the user reads says that background apps run on the
/// efficiency cores. EcoQoS asks Windows, which decides.
#[test]
fn no_product_text_claims_efficiency_cores() {
    for (name, text) in [
        ("app.slint", include_str!("../ui/app.slint")),
        ("main.rs", include_str!("main.rs")),
        ("service_client.rs", include_str!("service_client.rs")),
        ("USER_GUIDE.md", include_str!("../../../docs/USER_GUIDE.md")),
    ] {
        // One space between words, so a claim broken over two lines is found.
        let text = text
            .to_lowercase()
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        for claim in ["efficiency core", "efficiency-core", "efficient core"] {
            assert!(!text.contains(claim), "{name} says {claim:?}");
        }
        // "E-core" as a word of its own, not the tail of one such as
        // "engine-core".
        let e_core = text
            .match_indices("e-core")
            .any(|(at, _)| !text[..at].ends_with(char::is_alphabetic));
        assert!(!e_core, "{name} says \"E-core\"");
    }
}
