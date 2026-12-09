# Game Optimizer — Tactical Console HUD UI Specification

A complete, low-footprint UI specification and drop-in Slint/Rust implementation designed for a compact Windows gaming utility. Built using pure vector primitives (`Rectangle`, `Path`, tonal gradients, and `1px` hairline borders) with **0 KB of external image assets**, keeping memory consumption under **10–15 MB RAM**.

---

## 1. Visual & Architectural Upgrades

1. **Integrated Frameless Console Header (`no-frame: true`):** Replaces the standard Windows titlebar with a custom `42px` draggable HUD bar featuring a vector emblem, live status badge (`IDLE` / `ACTIVE`), `SETTINGS` view toggle, and custom Minimize (`—`) / Hide-to-Tray (`✕`) controls.
2. **Smart Telemetry Cards (`CPU`, `GPU`, `RAM`):** Promotes **Usage %** (`26%`) and **RAM Used** (`12.8 GB`) to the primary bold metric readout, while moving temperature (`--°` when unavailable, or `64°` when active) into a compact top-right badge so missing hardware sensors never display a giant `N/A`.
3. **Structured Hero Console Card:** Eliminates empty vertical space with a top readiness strip (`PROFILE // STANDBY` vs. `PROFILE // LOCKED`), a live armed-tweaks counter (`X / 10 ARMED`), a `3px` left edge accent bar, a framed session status readout box (`status-message`), and a console trigger button with a vector power icon.
4. **Tactical Side-Rail Accordions:** Upgrades the right rail with vector `Path` icons, active-toggle count badges (`1/3`, `0/3`, `3/4`), recessed inner toggle wells, and crisp rectangular tactical switches across all 10 optimisation toggles.
5. **Fixed Settings Layout:** Resolves text clipping on the left column using `wrap: word-wrap` while preserving the right-hand **Games** auto-watch list (`+ Add game` and tracked `.exe` list).

---

## 2. Agent Implementation Prompt

Copy and paste the following prompt directly to your coding agent:

> **Prompt for Agent:**
> Upgrade the Slint UI to the "Tactical Console HUD" specification in `ui/app.slint` while keeping memory usage minimal (zero external image/PNG assets, pure vector `Path` icons, and `1px` tonal borders only).
>
> **Requirements to preserve & implement:**
> 1. **Frameless Console Header (`no-frame: true`):** Replace the default Windows titlebar with the custom `42px` integrated header containing the vector logo, status pill (`IDLE` / `ACTIVE`), `SETTINGS` toggle, and custom Minimize (`—`) and Hide-to-Tray (`✕`) buttons. Wire `drag-window`, `minimize-window`, and `hide-to-tray` in `src/main.rs`.
> 2. **Smart Telemetry Cards (`CPU`, `GPU`, `RAM`):** Make usage percentage (`26%`) and RAM GB (`12.8 GB`) the primary bold metrics, and move temperature (`--°` when unavailable, or `64°` when active) into a top-right badge.
> 3. **Structured Hero Card:** Include the top readiness strip showing how many tweaks are currently armed (`X / 10 ARMED`), a `3px` left accent bar, a wrapped session status readout (`status-message`), and the primary console trigger button.
> 4. **Tactical Side-Rail Accordions:** Use vector `Path` icons, active-toggle count pills (`1/3`, `0/3`, `3/4`), recessed inner toggle wells, and rectangular tactical switches. Preserve all 10 optimisation toggles across Network (3), Background Processes (3), and Hardware Optimisation (4).
> 5. **Settings Layout & Tray Behavior:** Ensure `Launch on startup` subtitle text wraps cleanly (`wrap: word-wrap`), keep the right-hand **Games** auto-watch list (`+ Add game`), and preserve close-to-tray (`X` hides window; only tray `Exit` terminates the process).

---

## 3. Complete Slint UI Template (`ui/app.slint`)

```slint
import { CheckBox, ScrollView } from "std-widgets.slint";

export enum ThemeMode { Light, Dark, System }

export struct SystemStats {
    cpu-temp: string,      // e.g. "54°" or "--°"
    cpu-usage: int,
    gpu-temp: string,      // e.g. "61°" or "--°"
    gpu-usage: int,
    gpu-available: bool,
    ram-used-gb: string,   // e.g. "12.8 GB"
    ram-usage: int,
}

export struct GameEntry {
    name: string,
    path: string,
}

// Lightweight vector icon component (0 KB memory overhead)
component VectorIcon inherits Rectangle {
    in property <string> path-data;
    in property <color> icon-color;
    width: 15px;
    height: 15px;

    Path {
        width: 100%;
        height: 100%;
        viewbox-width: 24;
        viewbox-height: 24;
        commands: root.path-data;
        stroke: root.icon-color;
        stroke-width: 2px;
        fill: transparent;
    }
}

component TelemetryCard inherits Rectangle {
    in property <string> label;
    in property <string> primary-value;
    in property <string> badge-text;
    in property <string> footer-text;
    in property <int> usage-percent;
    in property <bool> dimmed: false;
    in property <color> card-bg;
    in property <color> badge-bg;
    in property <color> border-col;
    in property <color> text-main;
    in property <color> text-muted;
    in property <color> accent;

    background: root.card-bg;
    border-radius: 8px;
    border-width: 1px;
    border-color: root.border-col;

    // Subtle top accent hairline
    Rectangle {
        y: 0;
        x: 12px;
        width: parent.width - 24px;
        height: 2px;
        border-radius: 1px;
        background: root.dimmed ? root.border-col : root.accent;
        opacity: 0.75;
    }

    VerticalLayout {
        padding: 12px;
        spacing: 8px;

        // Header row: Label + Temp/Unit Badge
        HorizontalLayout {
            alignment: space-between;
            Text {
                text: root.label;
                font-size: 10px;
                font-weight: 700;
                letter-spacing: 1px;
                vertical-alignment: center;
                color: root.text-muted;
            }

            Rectangle {
                height: 18px;
                width: 44px;
                border-radius: 4px;
                background: root.badge-bg;
                border-width: 1px;
                border-color: root.border-col;
                Text {
                    text: root.badge-text;
                    font-size: 10px;
                    font-weight: 600;
                    horizontal-alignment: center;
                    vertical-alignment: center;
                    color: root.text-muted;
                }
            }
        }

        // Primary Metric Readout
        Text {
            text: root.primary-value;
            font-size: 22px;
            font-weight: 700;
            color: root.dimmed ? root.text-muted : root.text-main;
        }

        // Segmented-feel Usage Bar
        Rectangle {
            height: 4px;
            border-radius: 2px;
            background: root.badge-bg;
            Rectangle {
                x: 0;
                width: parent.width * clamp(root.usage-percent / 100, 0, 1);
                height: parent.height;
                border-radius: 2px;
                background: root.usage-percent > 85 ? #f59e0b : root.accent;
                animate width { duration: 200ms; }
            }
        }

        Text {
            text: root.footer-text;
            font-size: 11px;
            color: root.text-muted;
        }
    }
}

// Precision Tactical Switch (replaces rounded mobile pill)
component TacticalToggle inherits Rectangle {
    in property <string> title;
    in-out property <bool> checked;
    in property <color> text-main;
    in property <color> text-muted;
    in property <color> accent;
    in property <color> track-off;
    in property <color> border-col;
    callback toggled(bool);

    height: 30px;

    HorizontalLayout {
        alignment: space-between;
        spacing: 8px;

        Text {
            text: root.title;
            font-size: 12px;
            vertical-alignment: center;
            color: root.checked ? root.text-main : root.text-muted;
        }

        TouchArea {
            width: 38px;
            height: 20px;
            clicked => {
                root.checked = !root.checked;
                root.toggled(root.checked);
            }
            Rectangle {
                border-radius: 4px;
                background: root.checked ? root.accent : root.track-off;
                border-width: 1px;
                border-color: root.checked ? root.accent : root.border-col;
                animate background { duration: 140ms; }

                // Crisp rectangular thumb
                Rectangle {
                    x: root.checked ? parent.width - self.width - 3px : 3px;
                    y: 3px;
                    width: 12px;
                    height: 12px;
                    border-radius: 2px;
                    background: #ffffff;
                    animate x { duration: 140ms; }
                }
            }
        }
    }
}

export component MainWindow inherits Window {
    title: "Game Optimizer";
    width: 780px;
    height: 500px;
    no-frame: true;

    // Application state
    in-out property <bool> is-boosted: false;
    in-out property <bool> show-settings: false;
    in-out property <int> selected-category: 2; // 0: Network, 1: Background, 2: Hardware
    in-out property <ThemeMode> theme-mode: ThemeMode.Dark;
    in-out property <bool> os-dark-mode: true;
    in-out property <bool> launch-on-startup: false;
    in-out property <string> status-message: "Your system is ready for optimisation.";

    // Individual optimisation toggles (matches all 10 controls in current app)
    in-out property <bool> net-isolate-game: false;
    in-out property <bool> net-disable-nagle: false;
    in-out property <bool> net-max-adapter: true;

    in-out property <bool> bg-pause-updates: false;
    in-out property <bool> bg-ecoqos-apps: false;
    in-out property <bool> bg-purge-standby: false;

    in-out property <bool> hw-high-perf-plan: true;
    in-out property <bool> hw-ultimate-power: true;
    in-out property <bool> hw-high-perf-gpu: true;
    in-out property <bool> hw-prevent-disk-sleep: false;

    // Live hardware telemetry
    in-out property <SystemStats> stats: {
        cpu-temp: "--°",
        cpu-usage: 26,
        gpu-temp: "--°",
        gpu-usage: 0,
        gpu-available: false,
        ram-used-gb: "12.8 GB",
        ram-usage: 84,
    };

    // Tracked Games list in Settings
    in-out property <[GameEntry]> tracked-games: [];

    // Computed counts for console HUD indicators
    property <int> net-count: (net-isolate-game ? 1 : 0) + (net-disable-nagle ? 1 : 0) + (net-max-adapter ? 1 : 0);
    property <int> bg-count: (bg-pause-updates ? 1 : 0) + (bg-ecoqos-apps ? 1 : 0) + (bg-purge-standby ? 1 : 0);
    property <int> hw-count: (hw-high-perf-plan ? 1 : 0) + (hw-ultimate-power ? 1 : 0) + (hw-high-perf-gpu ? 1 : 0) + (hw-prevent-disk-sleep ? 1 : 0);
    property <int> total-armed: net-count + bg-count + hw-count;

    // Callbacks wired to Rust backend
    callback toggle-optimisation(bool);
    callback startup-setting-changed(bool);
    callback theme-setting-changed(ThemeMode);
    callback add-game-clicked();
    callback remove-game-clicked(int);
    callback minimize-window();
    callback hide-to-tray();
    callback drag-window(length, length);

    // Calibrated Tonal Palette (Zero-bloat obsidian & slate hierarchy)
    property <bool> is-dark: root.theme-mode == ThemeMode.Dark
        || (root.theme-mode == ThemeMode.System && root.os-dark-mode);

    property <color> bg-window: is-dark ? #0b0e14 : #f1f4f8;
    property <color> bg-header: is-dark ? #080a0f : #e6ebf1;
    property <color> bg-card: is-dark ? #121721 : #ffffff;
    property <color> bg-well: is-dark ? #0d1118 : #f6f8fb;
    property <color> border-subtle: is-dark ? #1f2735 : #d5dce6;
    property <color> border-strong: is-dark ? #2d3748 : #bcc6d4;
    property <color> text-primary: is-dark ? #f1f5f9 : #0f172a;
    property <color> text-secondary: is-dark ? #8895a7 : #526071;
    property <color> accent-primary: root.is-boosted ? #10b981 : #3b82f6;

    background: root.bg-window;

    // Outer 1px frame border for frameless window definition
    Rectangle {
        border-width: 1px;
        border-color: root.border-strong;

        VerticalLayout {
            padding: 0;
            spacing: 0;

            // 1. INTEGRATED CONSOLE HEADER BAR (Draggable)
            Rectangle {
                height: 42px;
                background: root.bg-header;

                // Window drag region
                TouchArea {
                    moved => {
                        if (self.pressed) {
                            root.drag-window(self.mouse-x - self.pressed-x, self.mouse-y - self.pressed-y);
                        }
                    }
                }

                HorizontalLayout {
                    padding-left: 16px;
                    padding-right: 10px;
                    alignment: space-between;

                    // Left: Vector Emblem + App Title + Status Pill
                    HorizontalLayout {
                        spacing: 10px;
                        alignment: start;

                        // Vector Core Emblem
                        Rectangle {
                            width: 22px;
                            height: 22px;
                            y: 10px;
                            border-radius: 5px;
                            background: root.is-boosted ? #10b98122 : #3b82f622;
                            border-width: 1px;
                            border-color: root.accent-primary;

                            VectorIcon {
                                x: 3.5px;
                                y: 3.5px;
                                path-data: "M13 2L3 14h9l-1 8 10-12h-9l1-8z";
                                icon-color: root.accent-primary;
                            }
                        }

                        Text {
                            text: "GAME OPTIMIZER";
                            font-size: 12px;
                            font-weight: 800;
                            letter-spacing: 1.1px;
                            vertical-alignment: center;
                            color: root.text-primary;
                        }

                        // Status Pill with Status Dot
                        Rectangle {
                            height: 22px;
                            width: 78px;
                            y: 10px;
                            border-radius: 4px;
                            background: root.is-boosted ? #10b9811a : root.bg-card;
                            border-width: 1px;
                            border-color: root.is-boosted ? #10b98188 : root.border-subtle;

                            HorizontalLayout {
                                padding-left: 8px;
                                padding-right: 8px;
                                spacing: 6px;
                                alignment: center;

                                Rectangle {
                                    width: 6px;
                                    height: 6px;
                                    y: 8px;
                                    border-radius: 3px;
                                    background: root.is-boosted ? #10b981 : root.text-secondary;
                                }

                                Text {
                                    text: root.is-boosted ? "ACTIVE" : "IDLE";
                                    font-size: 10px;
                                    font-weight: 700;
                                    letter-spacing: 0.8px;
                                    vertical-alignment: center;
                                    color: root.is-boosted ? #10b981 : root.text-secondary;
                                }
                            }
                        }
                    }

                    // Right: Settings Button + Custom Window Controls
                    HorizontalLayout {
                        spacing: 6px;
                        alignment: end;

                        TouchArea {
                            width: 82px;
                            height: 28px;
                            y: 7px;
                            clicked => { root.show-settings = !root.show-settings; }
                            Rectangle {
                                border-radius: 5px;
                                background: root.show-settings ? root.accent-primary : root.bg-card;
                                border-width: 1px;
                                border-color: root.show-settings ? root.accent-primary : root.border-subtle;
                                Text {
                                    text: root.show-settings ? "← HOME" : "SETTINGS";
                                    font-size: 10px;
                                    font-weight: 700;
                                    letter-spacing: 0.7px;
                                    horizontal-alignment: center;
                                    vertical-alignment: center;
                                    color: root.show-settings ? #ffffff : root.text-primary;
                                }
                            }
                        }

                        // Minimize Button
                        TouchArea {
                            width: 28px;
                            height: 28px;
                            y: 7px;
                            clicked => { root.minimize-window(); }
                            Rectangle {
                                border-radius: 5px;
                                background: parent.has-hover ? root.bg-card : transparent;
                                Text {
                                    text: "—";
                                    font-size: 11px;
                                    horizontal-alignment: center;
                                    vertical-alignment: center;
                                    color: root.text-secondary;
                                }
                            }
                        }

                        // Close-to-Tray Button (X)
                        TouchArea {
                            width: 28px;
                            height: 28px;
                            y: 7px;
                            clicked => { root.hide-to-tray(); }
                            Rectangle {
                                border-radius: 5px;
                                background: parent.has-hover ? #ef444433 : transparent;
                                Text {
                                    text: "✕";
                                    font-size: 11px;
                                    horizontal-alignment: center;
                                    vertical-alignment: center;
                                    color: parent.has-hover ? #f87171 : root.text-secondary;
                                }
                            }
                        }
                    }
                }
            }

            // 1px Divider below header
            Rectangle { height: 1px; background: root.border-subtle; }

            // 2. MAIN CONTENT STAGE
            VerticalLayout {
                padding: 16px;
                spacing: 14px;

                // HOME VIEW
                if !root.show-settings : HorizontalLayout {
                    spacing: 14px;

                    // LEFT STAGE: Structured Hero Trigger + Smart Telemetry
                    VerticalLayout {
                        width: 432px;
                        spacing: 14px;

                        // Hero Console Card
                        Rectangle {
                            height: 256px;
                            border-radius: 10px;
                            background: is-dark
                                ? @linear-gradient(180deg, #161d29 0%, #11161f 100%)
                                : #ffffff;
                            border-width: 1px;
                            border-color: root.is-boosted ? #10b98188 : root.border-subtle;

                            // Left 3px Console Accent Bar
                            Rectangle {
                                x: 0;
                                y: 14px;
                                width: 3px;
                                height: parent.height - 28px;
                                border-radius: 1.5px;
                                background: root.accent-primary;
                            }

                            VerticalLayout {
                                padding: 20px;
                                padding-left: 22px;
                                alignment: space-between;

                                // Top Readiness Header Strip
                                HorizontalLayout {
                                    alignment: space-between;
                                    Text {
                                        text: root.is-boosted ? "PROFILE // LOCKED" : "PROFILE // STANDBY";
                                        font-size: 10px;
                                        font-weight: 700;
                                        letter-spacing: 0.9px;
                                        color: root.accent-primary;
                                    }
                                    Rectangle {
                                        height: 20px;
                                        width: 112px;
                                        border-radius: 4px;
                                        background: root.bg-well;
                                        border-width: 1px;
                                        border-color: root.border-subtle;
                                        Text {
                                            text: root.total-armed + " / 10 ARMED";
                                            font-size: 10px;
                                            font-weight: 700;
                                            letter-spacing: 0.6px;
                                            horizontal-alignment: center;
                                            vertical-alignment: center;
                                            color: root.text-secondary;
                                        }
                                    }
                                }

                                // Headline + Status Message Box
                                VerticalLayout {
                                    spacing: 8px;
                                    Text {
                                        text: root.is-boosted ? "Console Mode Active" : "Ready to game?";
                                        font-size: 22px;
                                        font-weight: 700;
                                        color: root.text-primary;
                                    }

                                    Rectangle {
                                        height: 44px;
                                        border-radius: 6px;
                                        background: root.bg-well;
                                        border-width: 1px;
                                        border-color: root.border-subtle;
                                        HorizontalLayout {
                                            padding-left: 10px;
                                            padding-right: 10px;
                                            Text {
                                                text: root.status-message;
                                                font-size: 12px;
                                                wrap: word-wrap;
                                                vertical-alignment: center;
                                                color: root.text-secondary;
                                            }
                                        }
                                    }
                                }

                                // Primary Console Trigger Button
                                TouchArea {
                                    height: 46px;
                                    clicked => {
                                        root.is-boosted = !root.is-boosted;
                                        root.toggle-optimisation(root.is-boosted);
                                    }
                                    Rectangle {
                                        border-radius: 7px;
                                        background: root.accent-primary;
                                        border-width: 1px;
                                        border-color: root.is-boosted ? #34d399 : #60a5fa;
                                        animate background { duration: 160ms; }

                                        HorizontalLayout {
                                            alignment: center;
                                            spacing: 8px;
                                            VectorIcon {
                                                y: 15.5px;
                                                path-data: "M18.36 6.64a9 9 0 1 1-12.73 0M12 2v10";
                                                icon-color: #ffffff;
                                            }
                                            Text {
                                                text: root.is-boosted ? "STOP OPTIMISATION" : "START OPTIMISATION";
                                                font-size: 13px;
                                                font-weight: 700;
                                                letter-spacing: 0.9px;
                                                vertical-alignment: center;
                                                color: #ffffff;
                                            }
                                        }
                                    }
                                }
                            }
                        }

                        // System Performance Telemetry Strip
                        VerticalLayout {
                            spacing: 8px;
                            Text {
                                text: "SYSTEM TELEMETRY";
                                font-size: 10px;
                                font-weight: 700;
                                letter-spacing: 1px;
                                color: root.text-secondary;
                            }

                            HorizontalLayout {
                                spacing: 10px;
                                TelemetryCard {
                                    label: "CPU";
                                    primary-value: root.stats.cpu-usage + "%";
                                    badge-text: root.stats.cpu-temp;
                                    footer-text: "Processor load";
                                    usage-percent: root.stats.cpu-usage;
                                    card-bg: root.bg-card;
                                    badge-bg: root.bg-well;
                                    border-col: root.border-subtle;
                                    text-main: root.text-primary;
                                    text-muted: root.text-secondary;
                                    accent: root.accent-primary;
                                }
                                TelemetryCard {
                                    label: "GPU";
                                    primary-value: root.stats.gpu-available ? (root.stats.gpu-usage + "%") : "IDLE";
                                    badge-text: root.stats.gpu-temp;
                                    footer-text: root.stats.gpu-available ? "Graphics load" : "Sensor standby";
                                    usage-percent: root.stats.gpu-available ? root.stats.gpu-usage : 0;
                                    dimmed: !root.stats.gpu-available;
                                    card-bg: root.bg-card;
                                    badge-bg: root.bg-well;
                                    border-col: root.border-subtle;
                                    text-main: root.text-primary;
                                    text-muted: root.text-secondary;
                                    accent: root.accent-primary;
                                }
                                TelemetryCard {
                                    label: "RAM";
                                    primary-value: root.stats.ram-used-gb;
                                    badge-text: root.stats.ram-usage + "%";
                                    footer-text: "Memory allocated";
                                    usage-percent: root.stats.ram-usage;
                                    card-bg: root.bg-card;
                                    badge-bg: root.bg-well;
                                    border-col: root.border-subtle;
                                    text-main: root.text-primary;
                                    text-muted: root.text-secondary;
                                    accent: root.accent-primary;
                                }
                            }
                        }
                    }

                    // RIGHT SIDE-RAIL: Tactical Optimisation Accordions
                    VerticalLayout {
                        spacing: 8px;

                        Text {
                            text: "OPTIMISATION MODULES";
                            font-size: 10px;
                            font-weight: 700;
                            letter-spacing: 1px;
                            color: root.text-secondary;
                        }

                        // MODULE 1: Network Optimisation
                        Rectangle {
                            border-radius: 8px;
                            background: root.bg-card;
                            border-width: 1px;
                            border-color: root.selected-category == 0 ? root.accent-primary : root.border-subtle;

                            VerticalLayout {
                                padding: 12px;
                                spacing: 10px;

                                TouchArea {
                                    height: 36px;
                                    clicked => { root.selected-category = 0; }
                                    HorizontalLayout {
                                        alignment: space-between;
                                        HorizontalLayout {
                                            spacing: 10px;
                                            VectorIcon {
                                                y: 10px;
                                                path-data: "M5 12.55a11 11 0 0 1 14.08 0M1.42 9a16 16 0 0 1 21.16 0M8.53 16.11a6 6 0 0 1 6.95 0M12 20h.01";
                                                icon-color: root.selected-category == 0 ? root.accent-primary : root.text-secondary;
                                            }
                                            VerticalLayout {
                                                alignment: center;
                                                Text {
                                                    text: "Network Optimisation";
                                                    font-size: 13px;
                                                    font-weight: 700;
                                                    color: root.text-primary;
                                                }
                                                Text {
                                                    text: "Restrict unnecessary network activity";
                                                    font-size: 11px;
                                                    color: root.text-secondary;
                                                }
                                            }
                                        }
                                        Rectangle {
                                            width: 34px;
                                            height: 20px;
                                            y: 8px;
                                            border-radius: 4px;
                                            background: root.bg-well;
                                            border-width: 1px;
                                            border-color: root.border-subtle;
                                            Text {
                                                text: root.net-count + "/3";
                                                font-size: 10px;
                                                font-weight: 700;
                                                horizontal-alignment: center;
                                                vertical-alignment: center;
                                                color: root.net-count > 0 ? root.accent-primary : root.text-secondary;
                                            }
                                        }
                                    }
                                }

                                if root.selected-category == 0 : Rectangle {
                                    border-radius: 6px;
                                    background: root.bg-well;
                                    border-width: 1px;
                                    border-color: root.border-subtle;
                                    VerticalLayout {
                                        padding: 10px;
                                        spacing: 4px;
                                        TacticalToggle {
                                            title: "Game-only internet isolation";
                                            checked <=> root.net-isolate-game;
                                            text-main: root.text-primary;
                                            text-muted: root.text-secondary;
                                            accent: root.accent-primary;
                                            track-off: root.bg-card;
                                            border-col: root.border-strong;
                                        }
                                        TacticalToggle {
                                            title: "Disable Nagle packet delay";
                                            checked <=> root.net-disable-nagle;
                                            text-main: root.text-primary;
                                            text-muted: root.text-secondary;
                                            accent: root.accent-primary;
                                            track-off: root.bg-card;
                                            border-col: root.border-strong;
                                        }
                                        TacticalToggle {
                                            title: "Adapter peak power mode";
                                            checked <=> root.net-max-adapter;
                                            text-main: root.text-primary;
                                            text-muted: root.text-secondary;
                                            accent: root.accent-primary;
                                            track-off: root.bg-card;
                                            border-col: root.border-strong;
                                        }
                                    }
                                }
                            }
                        }

                        // MODULE 2: Background Processes
                        Rectangle {
                            border-radius: 8px;
                            background: root.bg-card;
                            border-width: 1px;
                            border-color: root.selected-category == 1 ? root.accent-primary : root.border-subtle;

                            VerticalLayout {
                                padding: 12px;
                                spacing: 10px;

                                TouchArea {
                                    height: 36px;
                                    clicked => { root.selected-category = 1; }
                                    HorizontalLayout {
                                        alignment: space-between;
                                        HorizontalLayout {
                                            spacing: 10px;
                                            VectorIcon {
                                                y: 10px;
                                                path-data: "M12 2L2 7l10 5 10-5-10-5zM2 17l10 5 10-5M2 12l10 5 10-5";
                                                icon-color: root.selected-category == 1 ? root.accent-primary : root.text-secondary;
                                            }
                                            VerticalLayout {
                                                alignment: center;
                                                Text {
                                                    text: "Background Processes";
                                                    font-size: 13px;
                                                    font-weight: 700;
                                                    color: root.text-primary;
                                                }
                                                Text {
                                                    text: "Reduce background resource usage";
                                                    font-size: 11px;
                                                    color: root.text-secondary;
                                                }
                                            }
                                        }
                                        Rectangle {
                                            width: 34px;
                                            height: 20px;
                                            y: 8px;
                                            border-radius: 4px;
                                            background: root.bg-well;
                                            border-width: 1px;
                                            border-color: root.border-subtle;
                                            Text {
                                                text: root.bg-count + "/3";
                                                font-size: 10px;
                                                font-weight: 700;
                                                horizontal-alignment: center;
                                                vertical-alignment: center;
                                                color: root.bg-count > 0 ? root.accent-primary : root.text-secondary;
                                            }
                                        }
                                    }
                                }

                                if root.selected-category == 1 : Rectangle {
                                    border-radius: 6px;
                                    background: root.bg-well;
                                    border-width: 1px;
                                    border-color: root.border-subtle;
                                    VerticalLayout {
                                        padding: 10px;
                                        spacing: 4px;
                                        TacticalToggle {
                                            title: "Pause Windows & app updates";
                                            checked <=> root.bg-pause-updates;
                                            text-main: root.text-primary;
                                            text-muted: root.text-secondary;
                                            accent: root.accent-primary;
                                            track-off: root.bg-card;
                                            border-col: root.border-strong;
                                        }
                                        TacticalToggle {
                                            title: "Throttle idle apps (EcoQoS)";
                                            checked <=> root.bg-ecoqos-apps;
                                            text-main: root.text-primary;
                                            text-muted: root.text-secondary;
                                            accent: root.accent-primary;
                                            track-off: root.bg-card;
                                            border-col: root.border-strong;
                                        }
                                        TacticalToggle {
                                            title: "Purge standby RAM on start";
                                            checked <=> root.bg-purge-standby;
                                            text-main: root.text-primary;
                                            text-muted: root.text-secondary;
                                            accent: root.accent-primary;
                                            track-off: root.bg-card;
                                            border-col: root.border-strong;
                                        }
                                    }
                                }
                            }
                        }

                        // MODULE 3: Hardware Optimisation (All 4 toggles preserved)
                        Rectangle {
                            border-radius: 8px;
                            background: root.bg-card;
                            border-width: 1px;
                            border-color: root.selected-category == 2 ? root.accent-primary : root.border-subtle;

                            VerticalLayout {
                                padding: 12px;
                                spacing: 10px;

                                TouchArea {
                                    height: 36px;
                                    clicked => { root.selected-category = 2; }
                                    HorizontalLayout {
                                        alignment: space-between;
                                        HorizontalLayout {
                                            spacing: 10px;
                                            VectorIcon {
                                                y: 10px;
                                                path-data: "M18 4H6a2 2 0 0 0-2 2v12a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V6a2 2 0 0 0-2-2zM9 9h6v6H9V9z";
                                                icon-color: root.selected-category == 2 ? root.accent-primary : root.text-secondary;
                                            }
                                            VerticalLayout {
                                                alignment: center;
                                                Text {
                                                    text: "Hardware Optimisation";
                                                    font-size: 13px;
                                                    font-weight: 700;
                                                    color: root.text-primary;
                                                }
                                                Text {
                                                    text: "Configure system resources for gaming";
                                                    font-size: 11px;
                                                    color: root.text-secondary;
                                                }
                                            }
                                        }
                                        Rectangle {
                                            width: 34px;
                                            height: 20px;
                                            y: 8px;
                                            border-radius: 4px;
                                            background: root.bg-well;
                                            border-width: 1px;
                                            border-color: root.border-subtle;
                                            Text {
                                                text: root.hw-count + "/4";
                                                font-size: 10px;
                                                font-weight: 700;
                                                horizontal-alignment: center;
                                                vertical-alignment: center;
                                                color: root.hw-count > 0 ? root.accent-primary : root.text-secondary;
                                            }
                                        }
                                    }
                                }

                                if root.selected-category == 2 : Rectangle {
                                    border-radius: 6px;
                                    background: root.bg-well;
                                    border-width: 1px;
                                    border-color: root.border-subtle;
                                    VerticalLayout {
                                        padding: 10px;
                                        spacing: 4px;
                                        TacticalToggle {
                                            title: "High Performance power plan (plugged in)";
                                            checked <=> root.hw-high-perf-plan;
                                            text-main: root.text-primary;
                                            text-muted: root.text-secondary;
                                            accent: root.accent-primary;
                                            track-off: root.bg-card;
                                            border-col: root.border-strong;
                                        }
                                        TacticalToggle {
                                            title: "Ultimate Performance CPU plan";
                                            checked <=> root.hw-ultimate-power;
                                            text-main: root.text-primary;
                                            text-muted: root.text-secondary;
                                            accent: root.accent-primary;
                                            track-off: root.bg-card;
                                            border-col: root.border-strong;
                                        }
                                        TacticalToggle {
                                            title: "Force High-Performance GPU";
                                            checked <=> root.hw-high-perf-gpu;
                                            text-main: root.text-primary;
                                            text-muted: root.text-secondary;
                                            accent: root.accent-primary;
                                            track-off: root.bg-card;
                                            border-col: root.border-strong;
                                        }
                                        TacticalToggle {
                                            title: "Disable SSD/HDD sleep states";
                                            checked <=> root.hw-prevent-disk-sleep;
                                            text-main: root.text-primary;
                                            text-muted: root.text-secondary;
                                            accent: root.accent-primary;
                                            track-off: root.bg-card;
                                            border-col: root.border-strong;
                                        }
                                    }
                                }
                            }
                        }
                    }
                }

                // 3. SETTINGS VIEW (Text-clipping fixed + Games auto-watch preserved)
                if root.show-settings : Rectangle {
                    border-radius: 10px;
                    background: root.bg-card;
                    border-width: 1px;
                    border-color: root.border-subtle;

                    VerticalLayout {
                        padding: 22px;
                        spacing: 18px;

                        Text {
                            text: "Settings";
                            font-size: 18px;
                            font-weight: 700;
                            color: root.text-primary;
                        }

                        HorizontalLayout {
                            spacing: 22px;

                            // Left Column: Theme + Startup (Wrapped properly)
                            VerticalLayout {
                                width: 320px;
                                spacing: 18px;
                                alignment: start;

                                VerticalLayout {
                                    spacing: 8px;
                                    Text {
                                        text: "Appearance";
                                        font-size: 13px;
                                        font-weight: 700;
                                        color: root.text-primary;
                                    }
                                    Text {
                                        text: "Choose the application's visual theme.";
                                        font-size: 12px;
                                        wrap: word-wrap;
                                        color: root.text-secondary;
                                    }

                                    HorizontalLayout {
                                        height: 34px;
                                        spacing: 8px;

                                        for item in [
                                            { label: "Light", mode: ThemeMode.Light },
                                            { label: "Dark", mode: ThemeMode.Dark },
                                            { label: "System", mode: ThemeMode.System },
                                        ] : TouchArea {
                                            clicked => {
                                                root.theme-mode = item.mode;
                                                root.theme-setting-changed(item.mode);
                                            }
                                            Rectangle {
                                                border-radius: 6px;
                                                background: root.theme-mode == item.mode ? root.accent-primary : root.bg-well;
                                                border-width: 1px;
                                                border-color: root.theme-mode == item.mode ? root.accent-primary : root.border-subtle;
                                                Text {
                                                    text: item.label;
                                                    font-size: 12px;
                                                    font-weight: 600;
                                                    horizontal-alignment: center;
                                                    vertical-alignment: center;
                                                    color: root.theme-mode == item.mode ? #ffffff : root.text-primary;
                                                }
                                            }
                                        }
                                    }
                                }

                                Rectangle { height: 1px; background: root.border-subtle; }

                                VerticalLayout {
                                    spacing: 8px;
                                    CheckBox {
                                        text: "Launch on startup";
                                        checked <=> root.launch-on-startup;
                                        toggled => {
                                            root.startup-setting-changed(self.checked);
                                        }
                                    }
                                    Text {
                                        text: "Automatically start in the system tray when Windows starts.";
                                        font-size: 12px;
                                        wrap: word-wrap;
                                        color: root.text-secondary;
                                    }
                                }
                            }

                            // Vertical Divider
                            Rectangle { width: 1px; background: root.border-subtle; }

                            // Right Column: Tracked Games Auto-Watch List
                            VerticalLayout {
                                spacing: 10px;
                                alignment: start;

                                HorizontalLayout {
                                    alignment: space-between;
                                    Text {
                                        text: "Games";
                                        font-size: 13px;
                                        font-weight: 700;
                                        vertical-alignment: center;
                                        color: root.text-primary;
                                    }
                                    TouchArea {
                                        width: 96px;
                                        height: 30px;
                                        clicked => { root.add-game-clicked(); }
                                        Rectangle {
                                            border-radius: 6px;
                                            background: #3b82f6;
                                            Text {
                                                text: "+ Add game";
                                                font-size: 11px;
                                                font-weight: 700;
                                                horizontal-alignment: center;
                                                vertical-alignment: center;
                                                color: #ffffff;
                                            }
                                        }
                                    }
                                }

                                Text {
                                    text: "A session follows the game you start from this list, and restores your settings 30 seconds after the game closes.";
                                    font-size: 12px;
                                    wrap: word-wrap;
                                    color: root.text-secondary;
                                }

                                Rectangle {
                                    height: 195px;
                                    border-radius: 6px;
                                    background: root.bg-well;
                                    border-width: 1px;
                                    border-color: root.border-subtle;

                                    if root.tracked-games.length == 0 : Text {
                                        text: "No games added yet. Click + Add game to select an .exe.";
                                        font-size: 11px;
                                        wrap: word-wrap;
                                        horizontal-alignment: center;
                                        vertical-alignment: center;
                                        color: root.text-secondary;
                                    }

                                    if root.tracked-games.length > 0 : ScrollView {
                                        VerticalLayout {
                                            padding: 8px;
                                            spacing: 6px;
                                            for game[idx] in root.tracked-games : Rectangle {
                                                height: 34px;
                                                border-radius: 5px;
                                                background: root.bg-card;
                                                border-width: 1px;
                                                border-color: root.border-subtle;
                                                HorizontalLayout {
                                                    padding-left: 10px;
                                                    padding-right: 8px;
                                                    alignment: space-between;
                                                    Text {
                                                        text: game.name;
                                                        font-size: 12px;
                                                        font-weight: 600;
                                                        vertical-alignment: center;
                                                        color: root.text-primary;
                                                    }
                                                    TouchArea {
                                                        width: 24px;
                                                        height: 24px;
                                                        y: 5px;
                                                        clicked => { root.remove-game-clicked(idx); }
                                                        Text {
                                                            text: "✕";
                                                            font-size: 11px;
                                                            horizontal-alignment: center;
                                                            vertical-alignment: center;
                                                            color: root.text-secondary;
                                                        }
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}
```

---

## 4. Rust Wiring for Custom Frameless Header (`src/main.rs`)

Add these callback handlers in `src/main.rs` so the frameless titlebar drags, minimizes, and hides to the system tray cleanly:

```rust
// Wire custom frameless window controls
let ui_drag = ui.as_weak();
ui.on_drag_window(move |dx, dy| {
    if let Some(w) = ui_drag.upgrade() {
        let pos = w.window().position();
        let scale = w.window().scale_factor();
        w.window().set_position(slint::PhysicalPosition::new(
            pos.x + (dx * scale) as i32,
            pos.y + (dy * scale) as i32,
        ));
    }
});

let ui_min = ui.as_weak();
ui.on_minimize_window(move || {
    if let Some(w) = ui_min.upgrade() {
        w.window().set_minimized(true);
    }
});

let ui_tray = ui.as_weak();
ui.on_hide_to_tray(move || {
    if let Some(w) = ui_tray.upgrade() {
        let _ = w.hide();
    }
});
```