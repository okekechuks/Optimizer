//! Deciding whether a process is protected (GO-032).
//!
//! The answer fails closed: a process is `Unprotected` only when everything
//! needed to judge it was read and nothing protects it. Anything that could
//! not be checked is protected as `Unverified`, with what was missing.
//!
//! Checks run in this order, and the first that matches gives the reason.
//! Every critical check comes before the user's game list, so listing a
//! system component as a game or dependency never makes its protection
//! weaker:
//!
//! 1. Game Optimizer's own programs.
//! 2. Protected names and folders whose category is critical (security,
//!    audio, display, input, networking, storage, drivers, anti-cheat).
//! 3. The Windows folder and the kernel's pseudo-processes.
//! 4. What Windows says: critical processes and protected processes.
//! 5. System and service accounts, and the services session.
//! 6. The user's game list: games, and each profile's listed dependencies.
//! 7. Protected names whose category is not critical (launchers).
//! 8. Programs started by a running game or by a game launcher.
//! 9. Another Windows session than the one being optimised.
//! 10. The program in the foreground.
//! 11. Programs with an audio session.
//! 12. Anything that could not be verified, including the context: which
//!     session is being optimised, and which program is in the foreground.

use game_detection::{DependencyRole, Listed, ProcessInfo, ProcessKey, ProcessTracker, ProfileSet};

use crate::audio::{AudioSessions, AudioState};
use crate::category::{Category, Classification, Protection};
use crate::facts::{Account, Facts};
use crate::path::ImagePath;
use crate::rules;

/// How many parents to follow when looking for a game above a process.
const MAX_ANCESTORS: usize = 32;

/// Names of the kernel's own processes, which have no image file.
const PSEUDO_PROCESSES: &[&str] = &[
    "system",
    "registry",
    "memory compression",
    "secure system",
    "system idle process",
];

/// The program the user is working in, as far as is known.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Foreground {
    /// Not reported, or not confirmed: every process is unverified.
    Unknown,
    /// Known to be no process that could be a target (the desktop, the lock
    /// screen, or a window of another session).
    Nothing,
    /// This process, from the foreground check (ADR-018).
    Process(ProcessKey),
}

/// What is known about the machine and the session being optimised.
pub struct Context<'a> {
    pub profiles: &'a ProfileSet,
    pub tracker: &'a ProcessTracker,
    pub foreground: Foreground,
    /// This process, so it is never a target even under another name.
    pub own_pid: u32,
    /// The Windows session being optimised. `None` leaves every process
    /// unverified: without it, another user's programs cannot be told apart.
    pub user_session: Option<u32>,
    /// Audio sessions, or `None` if they could not be listed.
    pub audio: Option<&'a AudioSessions>,
}

/// Classifies one process. `facts` are what the system said about it
/// (`facts::probe`); the default, nothing known, protects it as unverified.
pub fn classify(process: &ProcessInfo, facts: &Facts, ctx: &Context<'_>) -> Classification {
    match protection(process, facts, ctx) {
        Some(protection) => Classification::Protected(protection),
        None => Classification::Unprotected,
    }
}

fn protection(process: &ProcessInfo, facts: &Facts, ctx: &Context<'_>) -> Option<Protection> {
    let path = ImagePath::parse(&process.image);
    let name = path.file.as_str();
    let protect = |category, detail: String| Some(Protection::new(category, detail));

    if process.key.pid == ctx.own_pid {
        return protect(Category::Product, "this is Game Optimizer itself".into());
    }
    // A critical rule wins whether it matched the name or the folder: a
    // launcher-named program in an anti-cheat folder is anti-cheat.
    let (by_name, by_folder) = (rules::by_name(name), rules::by_folder(&path));
    if let Some((category, detail)) = [&by_name, &by_folder]
        .into_iter()
        .flatten()
        .find(|(category, _)| category.critical())
    {
        return protect(*category, detail.clone());
    }
    let rule = by_name.or(by_folder);
    if path.in_windows_folder() {
        return protect(
            Category::WindowsCore,
            "it runs from the Windows folder".into(),
        );
    }
    if !path.has_folders && PSEUDO_PROCESSES.contains(&name) {
        return protect(
            Category::WindowsCore,
            format!("{name} is part of the Windows kernel"),
        );
    }
    if facts.critical == Some(true) {
        return protect(
            Category::WindowsCore,
            "Windows would stop working if it ended".into(),
        );
    }
    if facts.protected == Some(true) {
        return protect(
            Category::WindowsCore,
            "Windows runs it as a protected process".into(),
        );
    }
    if process.session_id == Some(0) {
        return protect(
            Category::ServiceAccount,
            "it runs in the Windows services session".into(),
        );
    }
    if facts.account == Some(Account::Windows) {
        return protect(
            Category::ServiceAccount,
            "it runs as a Windows system or service account".into(),
        );
    }
    if let Some(found) = listed(ctx.profiles, name) {
        return Some(found);
    }
    if let Some((category, detail)) = rule {
        return protect(category, detail);
    }
    if let Some(starter) = started_by_game(process, ctx) {
        return protect(
            Category::GameDependency,
            format!("it was started by {starter}"),
        );
    }
    if let (Some(user), Some(session)) = (ctx.user_session, process.session_id)
        && session != user
    {
        return protect(
            Category::OtherSession,
            format!("it runs in Windows session {session}, not {user}"),
        );
    }
    if ctx.foreground == Foreground::Process(process.key) {
        return protect(
            Category::Foreground,
            "it is the program in use right now".into(),
        );
    }
    if let Some(audio) = ctx.audio
        && let Some(state) = audio.state(process.key.pid)
    {
        let detail = match state {
            AudioState::Active => "it is playing or recording sound",
            AudioState::Idle => "it has an open audio session",
        };
        return protect(Category::ActiveAudio, detail.into());
    }
    unverified(process, &path, facts, ctx)
}

/// The first thing that could not be read, as a protection. `None` when
/// everything was read.
fn unverified(
    process: &ProcessInfo,
    path: &ImagePath,
    facts: &Facts,
    ctx: &Context<'_>,
) -> Option<Protection> {
    let missing = if !path.has_folders {
        "where its program file is"
    } else if !process.key.create_time_known() {
        "when it started"
    } else if process.session_id.is_none() {
        "its Windows session"
    } else if facts.account.is_none() {
        "which account it runs as"
    } else if facts.critical.is_none() || facts.protected.is_none() {
        "whether Windows protects it"
    } else if ctx.audio.is_none() {
        "which programs use audio"
    } else if ctx.user_session.is_none() {
        "which Windows session is being optimised"
    } else if ctx.foreground == Foreground::Unknown {
        "which program is in use"
    } else {
        return None;
    };
    Some(Protection::new(
        Category::Unverified,
        format!("could not read {missing}"),
    ))
}

/// The game list's view of an executable: a listed game, or a dependency.
fn listed(profiles: &ProfileSet, name: &str) -> Option<Protection> {
    let mut found: Option<Protection> = None;
    for entry in profiles.listed_as(name) {
        let candidate = match entry {
            Listed::Game(profile) => Protection::new(
                Category::Game,
                format!("{} is in your game list", profile.display_name),
            ),
            Listed::Dependency(profile, role) => Protection::new(
                if role == DependencyRole::AntiCheat {
                    Category::AntiCheat
                } else {
                    Category::GameDependency
                },
                format!("{name} is a {} for {}", role.as_str(), profile.display_name),
            ),
        };
        // A game outranks an anti-cheat, which outranks other dependencies.
        let rank = |p: &Protection| match p.category {
            Category::Game => 0,
            Category::AntiCheat => 1,
            _ => 2,
        };
        if found.as_ref().is_none_or(|f| rank(&candidate) < rank(f)) {
            found = Some(candidate);
        }
    }
    found
}

/// What started this process, when it descends from a listed game or from a
/// game launcher: the game's display name, or "the launcher <file>".
///
/// A launcher's descendants are protected because a game started from Steam,
/// Epic or a game's own launcher is usually one of them, even when it is not
/// in the game list yet. Without this, such a game was throttled whenever it
/// was not in front and silent, and its anti-cheat refused part of the change
/// (Fortnite under Easy Anti-Cheat, 10 December 2026, GO-074).
///
/// The launcher rule is narrower than the game rule, because a launcher also
/// starts things that are not games:
/// - It does not reach through a browser or a wallpaper program. A browser
///   opened from a link in Steam stays an ordinary program, and so do the
///   tabs it starts.
/// - Every link up to the launcher must have known creation times. With an
///   unknown time a reused parent PID cannot be ruled out.
fn started_by_game(process: &ProcessInfo, ctx: &Context<'_>) -> Option<String> {
    let mut current = process;
    let mut launcher_may_apply =
        !NOT_FROM_LAUNCHER.contains(&process.file_name().to_ascii_lowercase().as_str());
    for _ in 0..MAX_ANCESTORS {
        let parent = ctx
            .tracker
            .get_by_pid(current.parent_pid)
            .filter(|parent| current.is_child_of(parent))?;
        if !(current.key.create_time_known() && parent.key.create_time_known()) {
            launcher_may_apply = false;
        }
        let game = ctx
            .profiles
            .listed_as(parent.file_name())
            .into_iter()
            .find_map(|entry| match entry {
                Listed::Game(profile) => Some(profile.display_name.clone()),
                Listed::Dependency(..) => None,
            });
        if game.is_some() {
            return game;
        }
        let parent_file = ImagePath::parse(&parent.image).file;
        if launcher_may_apply
            && matches!(rules::by_name(&parent_file), Some((Category::Launcher, _)))
        {
            return Some(format!("the launcher {parent_file}"));
        }
        if NOT_FROM_LAUNCHER.contains(&parent_file.to_ascii_lowercase().as_str()) {
            launcher_may_apply = false;
        }
        current = parent;
    }
    None
}

/// Programs a launcher may start that are not games: browsers and wallpaper
/// programs. Neither they nor what they start count as started by the
/// launcher. Lower case.
const NOT_FROM_LAUNCHER: &[&str] = &[
    "firefox.exe",
    "chrome.exe",
    "msedge.exe",
    "brave.exe",
    "opera.exe",
    "opera_gx.exe",
    "vivaldi.exe",
    "iexplore.exe",
    "wallpaper32.exe",
    "wallpaper64.exe",
];

#[cfg(test)]
mod tests {
    use super::*;

    fn info(pid: u32, create: u64, parent: u32, session: Option<u32>, image: &str) -> ProcessInfo {
        ProcessInfo {
            key: ProcessKey::new(pid, create),
            parent_pid: parent,
            session_id: session,
            image: image.to_owned(),
        }
    }

    /// An ordinary program in the user's session.
    fn app(pid: u32, image: &str) -> ProcessInfo {
        info(pid, 1_000 + u64::from(pid), 4, Some(1), image)
    }

    const FIREFOX: &str = r"\Device\HarddiskVolume3\Program Files\Mozilla Firefox\firefox.exe";

    fn profiles() -> ProfileSet {
        ProfileSet::from_json(
            r#"{"schema_version":1,"profiles":[
                {"id":"racer","display_name":"Racer","executables":["racer.exe"],
                 "dependencies":[
                   {"executable":"RacerAC.exe","role":"anti_cheat"},
                   {"executable":"RacerLauncher.exe","role":"launcher"}]},
                {"id":"shooter","display_name":"Shooter","executables":["shooter.exe"],
                 "dependencies":[{"executable":"racer.exe","role":"other"}]}]}"#,
        )
        .unwrap()
    }

    struct World {
        profiles: ProfileSet,
        tracker: ProcessTracker,
        audio: Option<AudioSessions>,
        foreground: Foreground,
        user_session: Option<u32>,
    }

    impl World {
        fn new() -> Self {
            Self {
                profiles: profiles(),
                tracker: ProcessTracker::new(),
                audio: Some(AudioSessions::default()),
                foreground: Foreground::Nothing,
                user_session: Some(1),
            }
        }

        fn classify(&self, process: &ProcessInfo, facts: &Facts) -> Classification {
            let ctx = Context {
                profiles: &self.profiles,
                tracker: &self.tracker,
                foreground: self.foreground,
                own_pid: 9_999,
                user_session: self.user_session,
                audio: self.audio.as_ref(),
            };
            classify(process, facts, &ctx)
        }

        fn category(&self, process: &ProcessInfo) -> Option<Category> {
            self.classify(process, &Facts::ordinary())
                .protection()
                .map(|p| p.category)
        }
    }

    #[test]
    fn an_ordinary_program_is_the_only_thing_left_unprotected() {
        let world = World::new();
        assert_eq!(
            world.classify(&app(100, FIREFOX), &Facts::ordinary()),
            Classification::Unprotected
        );
    }

    #[test]
    fn every_category_the_safety_policy_lists_is_protected() {
        let world = World::new();
        let cases = [
            (
                r"C:\Program Files\Windows Defender\MsMpEng.exe",
                Category::Security,
            ),
            (r"C:\Program Files\Foo\audiodg.exe", Category::Audio),
            (r"C:\Program Files\Foo\dwm.exe", Category::Display),
            (r"C:\Program Files\Foo\ctfmon.exe", Category::Input),
            (r"C:\Program Files\Foo\openvpn.exe", Category::Networking),
            (r"C:\Program Files\Foo\vssvc.exe", Category::Storage),
            (r"C:\Program Files\Foo\wudfhost.exe", Category::Driver),
            (r"D:\Games\Foo\BEService.exe", Category::AntiCheat),
            (r"C:\Program Files\Foo\steam.exe", Category::Launcher),
            // A critical folder outranks a name rule that is not critical.
            (r"D:\Games\BattlEye\steam.exe", Category::AntiCheat),
            (r"C:\Windows\System32\svchost.exe", Category::WindowsCore),
            (r"C:\Windows\explorer.exe", Category::WindowsCore),
            (r"C:\Foo\game-optimizer-service.exe", Category::Product),
        ];
        for (image, expected) in cases {
            assert_eq!(world.category(&app(100, image)), Some(expected), "{image}");
        }
    }

    /// Every program on the product owner's protected list ("Game Optimizer
    /// — Protected Windows Processes & Services Whitelist.md", 9 December
    /// 2026), at the path it runs from, is protected as a critical category.
    /// The facts are those of an ordinary program of the user, so the
    /// protection comes from the name and folder rules alone.
    #[test]
    fn the_owners_protected_list_is_covered() {
        let world = World::new();
        let sys = |name: &str| format!(r"C:\Windows\System32\{name}");
        let mut images: Vec<String> = [
            "smss.exe",
            "csrss.exe",
            "wininit.exe",
            "services.exe",
            "lsass.exe",
            "LsaIso.exe",
            "winlogon.exe",
            "LogonUI.exe",
            "svchost.exe",
            "dwm.exe",
            "fontdrvhost.exe",
            "sihost.exe",
            "RuntimeBroker.exe",
            "ctfmon.exe",
            "audiodg.exe",
            "conhost.exe",
            r"wbem\WmiPrvSE.exe",
            "taskhostw.exe",
            "Taskmgr.exe",
            "SecurityHealthService.exe",
            "SecurityHealthSystray.exe",
            "atieclxx.exe",
            "igfxEM.exe",
        ]
        .into_iter()
        .map(sys)
        .collect();
        images.extend(
            [
                r"C:\Windows\explorer.exe",
                r"C:\Windows\SystemApps\ShellExperienceHost_cw5n1h2txyewy\ShellExperienceHost.exe",
                r"C:\Windows\SystemApps\Microsoft.Windows.StartMenuExperienceHost_cw5n1h2txyewy\StartMenuExperienceHost.exe",
                r"C:\ProgramData\Microsoft\Windows Defender\Platform\4.18.25110.5-0\MsMpEng.exe",
                r"C:\ProgramData\Microsoft\Windows Defender\Platform\4.18.25110.5-0\NisSrv.exe",
                r"C:\Program Files\NVIDIA Corporation\NvContainer\nvcontainer.exe",
                r"C:\Windows\System32\DriverStore\FileRepository\nv_dispi.inf_amd64_0\Display.NvContainer\NVDisplay.Container.exe",
                r"C:\Program Files\AMD\CNext\CNext\amdrsserv.exe",
                r"C:\Program Files (x86)\EasyAntiCheat\EasyAntiCheat.exe",
                r"C:\Program Files (x86)\EasyAntiCheat_EOS\EasyAntiCheat_EOS.exe",
                r"C:\Program Files (x86)\Common Files\BattlEye\BEService.exe",
                r"C:\Program Files\Riot Vanguard\vgc.exe",
                r"C:\Program Files\Game Optimizer\game-optimizer.exe",
                r"C:\Program Files\Game Optimizer\game-optimizer-service.exe",
            ]
            .map(String::from),
        );
        for image in &images {
            let c = world.classify(&app(100, image), &Facts::ordinary());
            let p = c
                .protection()
                .unwrap_or_else(|| panic!("{image} not protected"));
            assert!(p.critical(), "{image}: {p}");
        }
        // The kernel's own processes, which have no file.
        for name in ["System", "Registry"] {
            let p = world.classify(&info(4, 0, 0, Some(0), name), &Facts::default());
            assert!(p.protection().unwrap().critical(), "{name}");
        }
    }

    #[test]
    fn the_game_list_protects_games_and_their_dependencies() {
        let world = World::new();
        let game = |name: &str| world.category(&app(100, &format!(r"D:\Games\{name}")));
        assert_eq!(game("Racer.exe"), Some(Category::Game));
        assert_eq!(game("RACER.EXE"), Some(Category::Game));
        assert_eq!(game("RacerAC.exe"), Some(Category::AntiCheat));
        assert_eq!(game("RacerLauncher.exe"), Some(Category::GameDependency));
        // A listed game that is not running is still protected.
        assert_eq!(game("shooter.exe"), Some(Category::Game));
        // A game outranks being listed as another profile's dependency.
        let p = world
            .classify(&app(100, r"D:\Games\racer.exe"), &Facts::ordinary())
            .protection()
            .cloned()
            .unwrap();
        assert!(p.detail.contains("Racer is in your game list"), "{p}");
    }

    #[test]
    fn what_a_game_started_is_protected_however_deep() {
        let mut world = World::new();
        let racer = info(200, 5_000, 4, Some(1), r"D:\Games\racer.exe");
        let helper = info(201, 6_000, 200, Some(1), r"D:\Games\crashreporter.exe");
        let nested = info(202, 7_000, 201, Some(1), r"D:\Games\nested.exe");
        let unrelated = info(300, 8_000, 4, Some(1), FIREFOX);
        for p in [&racer, &helper, &nested, &unrelated] {
            world.tracker.apply_start((*p).clone());
        }
        let p = world.classify(&nested, &Facts::ordinary());
        let p = p.protection().unwrap();
        assert_eq!(p.category, Category::GameDependency);
        assert!(p.detail.contains("started by Racer"), "{p}");
        assert!(
            !world
                .classify(&unrelated, &Facts::ordinary())
                .is_protected()
        );

        // A parent PID reused by a newer process is not the game.
        let reused = info(200, 9_000, 4, Some(1), r"C:\Program Files\Foo\foo.exe");
        let mut other = World::new();
        other.tracker.apply_start(reused);
        assert!(!other.classify(&helper, &Facts::ordinary()).is_protected());
    }

    /// A game that is not in the list yet, started the way Fortnite starts:
    /// Epic's launcher, then the game's own launcher, then the client
    /// (GO-074). The client and what it starts are protected; a program the
    /// launcher did not start is not.
    #[test]
    fn what_a_launcher_started_is_protected_even_unlisted() {
        let mut world = World::new();
        let epic = info(
            400,
            5_000,
            4,
            Some(1),
            r"C:\Program Files (x86)\Epic Games\Launcher\Portal\Binaries\Win64\EpicGamesLauncher.exe",
        );
        let launcher = info(
            401,
            6_000,
            400,
            Some(1),
            r"D:\Fortnite\FortniteLauncher.exe",
        );
        let client = info(
            402,
            7_000,
            401,
            Some(1),
            r"D:\Fortnite\FortniteGame\Binaries\Win64\FortniteClient-Win64-Shipping.exe",
        );
        let child = info(403, 8_000, 402, Some(1), r"D:\Fortnite\FortniteHelper.exe");
        let unrelated = info(300, 9_000, 4, Some(1), FIREFOX);
        for p in [&epic, &launcher, &client, &child, &unrelated] {
            world.tracker.apply_start((*p).clone());
        }
        let p = world.classify(&client, &Facts::ordinary());
        let p = p.protection().unwrap();
        assert_eq!(p.category, Category::GameDependency);
        assert!(
            p.detail.contains("the launcher fortnitelauncher.exe"),
            "{p}"
        );
        assert_eq!(world.category(&child), Some(Category::GameDependency));
        assert!(
            !world
                .classify(&unrelated, &Facts::ordinary())
                .is_protected()
        );

        // A launcher that has exited, with its PID reused by an ordinary
        // program, protects nothing.
        let mut other = World::new();
        other
            .tracker
            .apply_start(info(401, 10_000, 4, Some(1), FIREFOX));
        assert!(!other.classify(&client, &Facts::ordinary()).is_protected());
    }

    /// The launcher rule does not reach through a browser or a wallpaper
    /// program, nor across a link whose creation time is unknown. A game the
    /// launcher starts directly is still protected.
    #[test]
    fn a_launcher_does_not_protect_browsers_or_unknown_links() {
        let by_launcher = |p: &Classification| {
            p.protection()
                .is_some_and(|p| p.detail.contains("the launcher"))
        };
        let mut world = World::new();
        let steam = info(
            500,
            5_000,
            4,
            Some(1),
            r"C:\Program Files (x86)\Steam\steam.exe",
        );
        let browser = info(501, 6_000, 500, Some(1), FIREFOX);
        let tab = info(502, 7_000, 501, Some(1), FIREFOX);
        let wallpaper = info(
            503,
            6_500,
            500,
            Some(1),
            r"C:\Program Files (x86)\Steam\steamapps\common\wallpaper_engine\wallpaper64.exe",
        );
        let unknown = info(504, 0, 500, Some(1), r"D:\Games\Racer2\racer2.exe");
        let below_unknown = info(505, 8_000, 504, Some(1), r"D:\Games\Racer2\helper2.exe");
        let game = info(506, 9_000, 500, Some(1), r"D:\Games\Racer2\racer2.exe");
        for p in [
            &steam,
            &browser,
            &tab,
            &wallpaper,
            &unknown,
            &below_unknown,
            &game,
        ] {
            world.tracker.apply_start((*p).clone());
        }
        for p in [&browser, &tab, &wallpaper, &unknown, &below_unknown] {
            let c = world.classify(p, &Facts::ordinary());
            assert!(!by_launcher(&c), "{} {c:?}", p.image);
        }
        assert!(by_launcher(&world.classify(&game, &Facts::ordinary())));
    }

    #[test]
    fn windows_signals_protect_even_an_ordinary_looking_program() {
        let world = World::new();
        let p = app(100, FIREFOX);
        let with = |f: fn(&mut Facts)| {
            let mut facts = Facts::ordinary();
            f(&mut facts);
            world.classify(&p, &facts).protection().map(|p| p.category)
        };
        assert_eq!(
            with(|f| f.critical = Some(true)),
            Some(Category::WindowsCore)
        );
        assert_eq!(
            with(|f| f.protected = Some(true)),
            Some(Category::WindowsCore)
        );
        assert_eq!(
            with(|f| f.account = Some(Account::Windows)),
            Some(Category::ServiceAccount)
        );
        let services = info(100, 1_100, 4, Some(0), FIREFOX);
        assert_eq!(world.category(&services), Some(Category::ServiceAccount));
    }

    #[test]
    fn context_protects_the_foreground_other_sessions_and_audio_users() {
        let mut world = World::new();
        let p = app(100, FIREFOX);
        world.foreground = Foreground::Process(p.key);
        assert_eq!(world.category(&p), Some(Category::Foreground));
        world.foreground = Foreground::Nothing;

        let other = info(101, 1_101, 4, Some(3), FIREFOX);
        assert_eq!(world.category(&other), Some(Category::OtherSession));

        let mut audio = AudioSessions::default();
        audio.insert(100, AudioState::Idle);
        audio.insert(102, AudioState::Active);
        world.audio = Some(audio);
        for pid in [100, 102] {
            let p = world.classify(&app(pid, FIREFOX), &Facts::ordinary());
            assert_eq!(p.protection().unwrap().category, Category::ActiveAudio);
        }
        assert!(
            !world
                .classify(&app(103, FIREFOX), &Facts::ordinary())
                .is_protected()
        );
    }

    #[test]
    fn anything_that_could_not_be_read_is_protected_and_says_what() {
        let mut world = World::new();
        let cases: [(ProcessInfo, Facts, &str); 6] = [
            (
                app(100, "firefox.exe"),
                Facts::ordinary(),
                "where its program file is",
            ),
            (
                info(100, 0, 4, Some(1), FIREFOX),
                Facts::ordinary(),
                "when it started",
            ),
            (
                info(100, 1_100, 4, None, FIREFOX),
                Facts::ordinary(),
                "its Windows session",
            ),
            (
                app(100, FIREFOX),
                Facts {
                    account: None,
                    ..Facts::ordinary()
                },
                "which account it runs as",
            ),
            (
                app(100, FIREFOX),
                Facts {
                    critical: None,
                    ..Facts::ordinary()
                },
                "whether Windows protects it",
            ),
            (
                app(100, FIREFOX),
                Facts::default(),
                "which account it runs as",
            ),
        ];
        for (process, facts, missing) in cases {
            let c = world.classify(&process, &facts);
            let p = c
                .protection()
                .unwrap_or_else(|| panic!("{missing} not protected"));
            assert_eq!(p.category, Category::Unverified);
            assert!(p.detail.contains(missing), "{p}");
            assert!(!p.critical());
        }
        // Missing context fails closed too.
        let missing = |world: &World| {
            world
                .classify(&app(100, FIREFOX), &Facts::ordinary())
                .protection()
                .map(|p| (p.category, p.detail.clone()))
        };
        world.foreground = Foreground::Unknown;
        let (category, detail) = missing(&world).expect("unknown foreground");
        assert_eq!(category, Category::Unverified);
        assert!(detail.contains("which program is in use"), "{detail}");
        world.foreground = Foreground::Nothing;
        world.user_session = None;
        let (category, detail) = missing(&world).expect("unknown session");
        assert_eq!(category, Category::Unverified);
        assert!(detail.contains("which Windows session"), "{detail}");
        // Another session's program, when the session being optimised is
        // not known, is protected as well.
        let other = info(101, 1_101, 4, Some(3), FIREFOX);
        assert!(world.classify(&other, &Facts::ordinary()).is_protected());
        world.user_session = Some(1);
        world.audio = None;
        let (_, detail) = missing(&world).expect("unknown audio");
        assert!(detail.contains("which programs use audio"), "{detail}");
    }

    #[test]
    fn listing_a_system_component_as_a_game_does_not_weaken_its_protection() {
        let world = World {
            profiles: ProfileSet::from_json(
                r#"{"schema_version":1,"profiles":[
                    {"id":"a","display_name":"A","executables":["audiodg.exe"],
                     "dependencies":[{"executable":"MsMpEng.exe","role":"other"},
                                     {"executable":"steam.exe","role":"launcher"}]}]}"#,
            )
            .unwrap(),
            ..World::new()
        };
        let category = |image: &str| world.category(&app(100, image));
        assert_eq!(
            category(r"C:\Program Files\Foo\audiodg.exe"),
            Some(Category::Audio)
        );
        assert_eq!(
            category(r"C:\Program Files\Foo\MsMpEng.exe"),
            Some(Category::Security)
        );
        // Windows facts outrank the list as well.
        let windows = app(100, r"C:\Windows\System32\audiodg.exe");
        assert_eq!(world.category(&windows), Some(Category::Audio));
        let critical = Facts {
            critical: Some(true),
            ..Facts::ordinary()
        };
        let p = world.classify(&app(100, r"D:\Games\other.exe"), &critical);
        assert_eq!(p.protection().unwrap().category, Category::WindowsCore);
        // A non-critical rule gives way to the list: a launcher listed as
        // a dependency is that game's dependency.
        assert_eq!(
            category(r"C:\Program Files\Foo\steam.exe"),
            Some(Category::GameDependency)
        );
    }

    #[test]
    fn the_kernels_pseudo_processes_are_windows_not_unverified() {
        let world = World::new();
        for name in ["System", "Registry", "Memory Compression", "Secure System"] {
            let process = info(4, 0, 0, Some(0), name);
            assert_eq!(
                world
                    .classify(&process, &Facts::default())
                    .protection()
                    .unwrap()
                    .category,
                Category::WindowsCore,
                "{name}"
            );
        }
    }

    #[test]
    fn this_process_is_protected_under_any_name() {
        let world = World::new();
        let me = app(9_999, r"C:\Temp\renamed.exe");
        assert_eq!(world.category(&me), Some(Category::Product));
    }

    #[test]
    fn critical_categories_are_the_infrastructure_ones() {
        use Category::*;
        for c in [
            WindowsCore,
            Security,
            Audio,
            Display,
            Input,
            Networking,
            Storage,
            Driver,
            AntiCheat,
            Product,
            ServiceAccount,
        ] {
            assert!(c.critical(), "{c:?}");
        }
        for c in [
            Game,
            GameDependency,
            Launcher,
            Foreground,
            ActiveAudio,
            OtherSession,
            Unverified,
        ] {
            assert!(!c.critical(), "{c:?}");
        }
    }

    #[test]
    fn a_protection_reads_as_a_skip_reason() {
        let world = World::new();
        let c = world.classify(
            &app(100, r"C:\Program Files\Foo\audiodg.exe"),
            &Facts::ordinary(),
        );
        assert_eq!(
            c.protection().unwrap().to_string(),
            "protected (audio): audiodg.exe is on the protected list"
        );
    }
}
