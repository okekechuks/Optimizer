//! Which program files keep network access during a session (ADR-031,
//! ADR-038, GO-044 step 1).
//!
//! The decision is per program file, because Windows' filtering platform
//! matches files, not processes. A file keeps network access if any process
//! that runs it is protected by the classifier, or if its name is on the
//! keep-online list. Every other file of the user is to be blocked.
//!
//! The classifier is asked without the foreground program and without the
//! audio sessions: being in use protects a process from throttling, not its
//! network access (D3). Everything else it protects keeps access: the
//! Windows folder, the critical categories (security, audio, display, input,
//! networking with the VPN clients it knows, storage, drivers, anti-cheat,
//! this product, system and service accounts), the games in the list with
//! their dependencies and the programs they started, launchers, other
//! Windows sessions, and anything that could not be verified. So a file that
//! a service or another session also runs is never blocked.
//!
//! Crash reporters and installers stay online (owner, 11 December 2026). The
//! classifier covers some of them: Unreal's crash reporter is a game
//! dependency on its lists, a game's own reporter is a program the game
//! started, and Windows Installer and installers that run as a system account
//! are protected. The rest are recognised by name here.
//!
//! Nothing here blocks anything. It only works out the plan.

use std::collections::{BTreeMap, BTreeSet};

use game_detection::{ProcessInfo, ProcessKey};

use crate::audio::AudioSessions;
use crate::category::{Category, Classification};
use crate::classify::{Context, Foreground, classify};
use crate::facts::Facts;
use crate::path::ImagePath;

/// File names, lowercase, that keep network access whatever the classifier
/// says, and why.
const BUILT_IN: &[(&str, &str)] = &[
    // D4: other programs, the UI of this product among them, show their
    // pages through the WebView2 runtime. The development PC runs it from
    // Program Files (x86)\Microsoft\EdgeWebView.
    (
        "msedgewebview2.exe",
        "the WebView2 runtime, which other programs show pages with",
    ),
    // D2: voice chat. Discord runs on the development PC. The other names are
    // the vendors' client programs and were not seen on it, so a wrong one
    // only leaves that program blocked.
    ("discord.exe", "voice chat"),
    ("discordptb.exe", "voice chat"),
    ("discordcanary.exe", "voice chat"),
    ("teamspeak.exe", "voice chat"),
    ("ts3client_win64.exe", "voice chat"),
    ("ts3client_win32.exe", "voice chat"),
    ("mumble.exe", "voice chat"),
];

/// Parts of a file name, lowercase, that mark a crash reporter or an
/// installer, and what it is. Seen on the development PC:
/// `bravecrashhandler.exe`, `redengineerrorreporter.exe`,
/// `codesetup-stable-<hash>.exe` and Epic's `...installhelper.exe`. A bare
/// "install" is not used: it would also match `omeninstallmonitor.exe`,
/// which watches for installs and is blocked like the rest of OMEN.
const KINDS: &[(&str, &str)] = &[
    ("crashhandler", "a crash reporter"),
    ("crash_handler", "a crash reporter"),
    ("crashpad", "a crash reporter"),
    ("crashreport", "a crash reporter"),
    ("errorreporter", "a crash reporter"),
    ("setup", "an installer"),
    ("installer", "an installer"),
    ("installhelper", "an installer"),
    ("unins", "an uninstaller"),
];

/// What a file name says it is, if it is a crash reporter or an installer.
/// Inno Setup runs its installer from a copy named `<setup>.tmp`.
fn kind(file: &str) -> Option<&'static str> {
    if file.ends_with(".tmp") {
        return Some("an installer");
    }
    KINDS
        .iter()
        .find(|(part, _)| file.contains(part))
        .map(|&(_, what)| what)
}

/// App updaters, by file name, lowercase, and whose they are. During a
/// session that holds updates (ADR-041) they lose network access whatever
/// the classifier says, even when a service or another session runs them:
/// the owner wants no update during play that they did not start (13
/// December 2026). None of them is needed for Windows to run. Seen on the
/// development PC: the Edge and Brave updaters (services), Office's
/// Click-to-Run service and client, and the HidHide and ViGEm updaters
/// (scheduled tasks). The others are the vendors' usual names.
const UPDATERS: &[(&str, &str)] = &[
    ("microsoftedgeupdate.exe", "Microsoft Edge's updater"),
    ("braveupdate.exe", "Brave's updater"),
    ("googleupdate.exe", "Google's updater"),
    ("officeclicktorun.exe", "Microsoft Office's updater"),
    ("officec2rclient.exe", "Microsoft Office's updater"),
    ("adobearm.exe", "Adobe's updater"),
    ("armsvc.exe", "Adobe's updater"),
    ("maintenanceservice.exe", "Mozilla's updater"),
    ("jusched.exe", "Java's updater"),
    ("jucheck.exe", "Java's updater"),
    // Squirrel, which Discord and other Electron apps update with. Discord
    // itself is a separate file and keeps voice chat (D2).
    ("update.exe", "an app updater"),
    ("updater.exe", "an app updater"),
    ("nefarius_hidhide_updater.exe", "HidHide's updater"),
    ("vigembusupdater.exe", "ViGEm's updater"),
];

/// Whose updater a file is, if it is one (ADR-041).
pub fn updater(file: &str) -> Option<&'static str> {
    let file = file.trim().to_lowercase();
    UPDATERS
        .iter()
        .find(|(name, _)| *name == file)
        .map(|&(_, whose)| whose)
}

/// What a network plan blocks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scope {
    /// Every file nothing keeps online, and the updaters (ADR-031, ADR-041).
    Everything,
    /// The updaters only: updates are held, the rest keeps its access
    /// (ADR-041).
    UpdatersOnly,
}

/// The most programs the user may add to the keep-online list (GO-045). Far
/// above any real list; a longer one is refused rather than cut, so nothing
/// the user listed is silently blocked.
pub const MAX_KEEP_ONLINE: usize = 128;

/// The longest file name Windows allows.
const MAX_FILE_NAME_LEN: usize = 255;

/// Checks that `name` is a bare program file name such as `app.exe`, as the
/// user may put on the keep-online list, and returns it in lowercase. The
/// error says why not, in words the UI can show.
pub fn check_file_name(name: &str) -> Result<String, String> {
    let name = name.trim();
    if name.is_empty()
        || name.chars().count() > MAX_FILE_NAME_LEN
        || name
            .chars()
            .any(|c| c.is_control() || "\\/:*?\"<>|".contains(c))
    {
        return Err(format!(
            "'{name}' must be a program's file name such as app.exe, not a path"
        ));
    }
    let lower = name.to_lowercase();
    if lower.len() <= 4 || !lower.ends_with(".exe") {
        return Err(format!("'{name}' must be an .exe file name"));
    }
    Ok(lower)
}

/// The keep-online list: the built-in names, and the programs the user added
/// (D6, GO-045).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct KeepOnline {
    added: BTreeSet<String>,
}

impl KeepOnline {
    /// The built-in names only.
    pub fn new() -> Self {
        Self::default()
    }

    /// The built-in names and the programs the user listed, each checked
    /// with [`check_file_name`]. The first name that fails, or a list longer
    /// than [`MAX_KEEP_ONLINE`], refuses the whole list.
    pub fn with_names<S: AsRef<str>>(names: &[S]) -> Result<Self, String> {
        if names.len() > MAX_KEEP_ONLINE {
            return Err(format!(
                "the keep-online list may have at most {MAX_KEEP_ONLINE} programs"
            ));
        }
        let mut keep = Self::new();
        for name in names {
            keep.added.insert(check_file_name(name.as_ref())?);
        }
        Ok(keep)
    }

    /// Keeps every program file with this name online.
    pub fn add(&mut self, file_name: &str) {
        let name = file_name.trim().to_lowercase();
        if !name.is_empty() {
            self.added.insert(name);
        }
    }

    /// The programs the user added, lowercase.
    pub fn added(&self) -> impl Iterator<Item = &str> {
        self.added.iter().map(String::as_str)
    }

    /// Why a file with this name, lowercase, stays online, if it does.
    fn reason(&self, file: &str) -> Option<String> {
        if let Some((_, why)) = BUILT_IN.iter().find(|(name, _)| *name == file) {
            return Some(format!("{file} is kept online: {why}"));
        }
        if let Some(what) = kind(file) {
            return Some(format!("{file} is kept online: {what}"));
        }
        self.added
            .contains(file)
            .then(|| format!("{file} is on your keep-online list"))
    }
}

/// What one process says about its file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Access {
    /// The file keeps network access, and why.
    Keep(String),
    /// The file is kept online only because something about this process
    /// could not be read, and why. A process that exits while it is being
    /// inspected reads like this, so on its own it is no reason to lift a
    /// block that already exists.
    Unsure(String),
    /// Nothing keeps it online.
    Block,
}

/// What `process` says about its program file. `facts` are what the system
/// said about it (`facts::probe`). `ctx.foreground` and `ctx.audio` are not
/// used (D3).
pub fn access(
    process: &ProcessInfo,
    facts: &Facts,
    ctx: &Context<'_>,
    keep: &KeepOnline,
) -> Access {
    access_in(Scope::Everything, process, facts, ctx, keep)
}

/// [`access`] for a plan of `scope`. The user's own keep-online list comes
/// first, then the updaters, which are blocked in both scopes (ADR-041).
pub fn access_in(
    scope: Scope,
    process: &ProcessInfo,
    facts: &Facts,
    ctx: &Context<'_>,
    keep: &KeepOnline,
) -> Access {
    let image = ImagePath::parse(&process.image);
    let file = image.file;
    if keep.added.contains(&file) {
        return Access::Keep(format!("{file} is on your keep-online list"));
    }
    if updater(&file).is_some() {
        // A rule names a full path. Without one, as for a service's process
        // when this runs without administrator rights, nothing can be
        // blocked.
        return if image.has_folders {
            Access::Block
        } else {
            Access::Keep(format!("{file}: its folder is not known"))
        };
    }
    if scope == Scope::UpdatersOnly {
        return Access::Keep(format!("{file} is not an updater"));
    }
    let no_audio = AudioSessions::default();
    let ctx = Context {
        profiles: ctx.profiles,
        tracker: ctx.tracker,
        foreground: Foreground::Nothing,
        own_pid: ctx.own_pid,
        user_session: ctx.user_session,
        audio: Some(&no_audio),
    };
    if let Classification::Protected(p) = classify(process, facts, &ctx) {
        let why = format!("{}: {}", p.category.label(), p.detail);
        return if p.category == Category::Unverified {
            Access::Unsure(why)
        } else {
            Access::Keep(why)
        };
    }
    match keep.reason(&file) {
        Some(why) => Access::Keep(why),
        None => Access::Block,
    }
}

/// One program file of the plan.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct File {
    /// The image path as the process list gives it.
    pub image: String,
    /// The file name, lowercase.
    pub name: String,
    /// Why it keeps network access. `None`: it is to be blocked.
    pub keep: Option<String>,
    /// Whether at least one process keeps it for a reason that was read.
    /// `false` with a reason: it is kept only because of `unsure`.
    pub certain: bool,
    /// The processes that keep it only because they could not be read.
    pub unsure: Vec<ProcessKey>,
    /// The processes that run it.
    pub processes: Vec<ProcessKey>,
}

impl File {
    pub fn blocked(&self) -> bool {
        self.keep.is_none()
    }
}

/// The decision for every program file seen, keyed by the image path,
/// lowercase. A file is blocked only if no process that runs it keeps it
/// online.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Plan {
    files: BTreeMap<String, File>,
}

impl Plan {
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds what one process says. A process without an image path, such as
    /// a kernel pseudo-process, has no file to decide and is left out.
    pub fn add(&mut self, process: &ProcessInfo, access: Access) {
        let image = process.image.trim();
        if image.is_empty() {
            return;
        }
        let file = self
            .files
            .entry(image.to_lowercase())
            .or_insert_with(|| File {
                image: image.to_owned(),
                name: ImagePath::parse(image).file,
                keep: None,
                certain: false,
                unsure: Vec::new(),
                processes: Vec::new(),
            });
        if !file.processes.contains(&process.key) {
            file.processes.push(process.key);
        }
        match access {
            // A reason that was read replaces one that was not.
            Access::Keep(why) if !file.certain => {
                file.keep = Some(why);
                file.certain = true;
            }
            Access::Unsure(why) => {
                if !file.unsure.contains(&process.key) {
                    file.unsure.push(process.key);
                }
                file.keep.get_or_insert(why);
            }
            Access::Keep(_) | Access::Block => {}
        }
    }

    /// The file with this image path, in any case.
    pub fn get(&self, image: &str) -> Option<&File> {
        self.files.get(&image.trim().to_lowercase())
    }

    pub fn files(&self) -> impl Iterator<Item = &File> {
        self.files.values()
    }

    pub fn blocked(&self) -> impl Iterator<Item = &File> {
        self.files().filter(|f| f.blocked())
    }

    pub fn kept(&self) -> impl Iterator<Item = &File> {
        self.files().filter(|f| !f.blocked())
    }
}

/// The plan for `processes`, with `facts` read for each (`facts::probe` on a
/// live system).
pub fn plan<'a>(
    processes: impl IntoIterator<Item = &'a ProcessInfo>,
    facts: impl FnMut(&ProcessInfo) -> Facts,
    ctx: &Context<'_>,
    keep: &KeepOnline,
) -> Plan {
    plan_in(Scope::Everything, processes, facts, ctx, keep)
}

/// [`plan`] for a plan of `scope` (ADR-041).
pub fn plan_in<'a>(
    scope: Scope,
    processes: impl IntoIterator<Item = &'a ProcessInfo>,
    mut facts: impl FnMut(&ProcessInfo) -> Facts,
    ctx: &Context<'_>,
    keep: &KeepOnline,
) -> Plan {
    let mut plan = Plan::new();
    for process in processes {
        // An updater needs no facts: it is blocked whatever they say.
        let access = access_in(scope, process, &facts(process), ctx, keep);
        plan.add(process, access);
    }
    plan
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::AudioState;
    use crate::category::Category;
    use crate::facts::Account;
    use game_detection::{ProcessTracker, ProfileSet};

    const FIREFOX: &str = r"\Device\HarddiskVolume3\Program Files\Mozilla Firefox\firefox.exe";

    fn info(pid: u32, parent: u32, session: Option<u32>, image: &str) -> ProcessInfo {
        ProcessInfo {
            key: ProcessKey::new(pid, 1_000 + u64::from(pid)),
            parent_pid: parent,
            session_id: session,
            image: image.to_owned(),
        }
    }

    fn app(pid: u32, image: &str) -> ProcessInfo {
        info(pid, 4, Some(1), image)
    }

    struct World {
        profiles: ProfileSet,
        tracker: ProcessTracker,
        audio: Option<AudioSessions>,
        foreground: Foreground,
        user_session: Option<u32>,
        keep: KeepOnline,
    }

    impl World {
        fn new(processes: &[ProcessInfo]) -> Self {
            let mut tracker = ProcessTracker::new();
            tracker.reconcile(processes.to_vec());
            Self {
                profiles: ProfileSet::from_json(
                    r#"{"schema_version":1,"profiles":[
                        {"id":"racer","display_name":"Racer","executables":["racer.exe"],
                         "dependencies":[{"executable":"RacerAC.exe","role":"anti_cheat"}]}]}"#,
                )
                .unwrap(),
                tracker,
                audio: Some(AudioSessions::default()),
                foreground: Foreground::Nothing,
                user_session: Some(1),
                keep: KeepOnline::new(),
            }
        }

        fn ctx(&self) -> Context<'_> {
            Context {
                profiles: &self.profiles,
                tracker: &self.tracker,
                foreground: self.foreground,
                own_pid: 9_999,
                user_session: self.user_session,
                audio: self.audio.as_ref(),
            }
        }

        fn access_with(&self, process: &ProcessInfo, facts: &Facts) -> Access {
            access(process, facts, &self.ctx(), &self.keep)
        }

        fn access(&self, process: &ProcessInfo) -> Access {
            self.access_with(process, &Facts::ordinary())
        }

        fn kept(&self, process: &ProcessInfo) -> bool {
            matches!(self.access(process), Access::Keep(_) | Access::Unsure(_))
        }
    }

    fn reason(access: Access) -> String {
        match access {
            Access::Keep(why) | Access::Unsure(why) => why,
            Access::Block => panic!("blocked"),
        }
    }

    #[test]
    fn an_ordinary_program_is_blocked() {
        let firefox = app(10, FIREFOX);
        let world = World::new(std::slice::from_ref(&firefox));
        assert_eq!(world.access(&firefox), Access::Block);
    }

    #[test]
    fn the_program_in_use_is_blocked_like_any_other() {
        // D3: the classifier protects it from throttling, not from blocking.
        let firefox = app(10, FIREFOX);
        let mut world = World::new(std::slice::from_ref(&firefox));
        world.foreground = Foreground::Process(firefox.key);
        let mut sessions = AudioSessions::default();
        sessions.insert(10, AudioState::Active);
        world.audio = Some(sessions);
        let ctx = world.ctx();
        assert!(classify(&firefox, &Facts::ordinary(), &ctx).is_protected());
        assert_eq!(world.access(&firefox), Access::Block);
    }

    #[test]
    fn an_unknown_foreground_or_audio_list_does_not_keep_a_program_online() {
        let firefox = app(10, FIREFOX);
        let mut world = World::new(std::slice::from_ref(&firefox));
        world.foreground = Foreground::Unknown;
        world.audio = None;
        assert_eq!(world.access(&firefox), Access::Block);
    }

    #[test]
    fn games_their_programs_and_launchers_stay_online() {
        let game = app(20, r"C:\Games\Racer\racer.exe");
        let child = info(21, 20, Some(1), r"C:\Games\Racer\helper.exe");
        let ac = app(22, r"C:\Games\Racer\RacerAC.exe");
        let steam = app(23, r"C:\Program Files (x86)\Steam\steam.exe");
        let world = World::new(&[game.clone(), child.clone(), ac.clone(), steam.clone()]);
        assert!(reason(world.access(&game)).starts_with("game:"));
        assert!(reason(world.access(&child)).contains("started by Racer"));
        assert!(reason(world.access(&ac)).starts_with("anti-cheat:"));
        assert!(reason(world.access(&steam)).starts_with("game launcher:"));
    }

    #[test]
    fn windows_services_other_sessions_and_this_product_stay_online() {
        let notepad = app(30, r"C:\Windows\System32\notepad.exe");
        let service = info(31, 4, Some(0), r"C:\Program Files\Vendor\agent.exe");
        let other = info(32, 4, Some(2), FIREFOX);
        let vpn = app(33, r"C:\Program Files\Windscribe\Windscribe.exe");
        let own = app(
            9_999,
            r"C:\Program Files\GameOptimizer\game-optimizer-service.exe",
        );
        let world = World::new(&[]);
        for p in [&notepad, &service, &other, &vpn, &own] {
            assert!(world.kept(p), "{}", p.image);
        }
        assert!(reason(world.access(&vpn)).starts_with("networking:"));
        let system = Facts {
            account: Some(Account::Windows),
            ..Facts::ordinary()
        };
        let as_system = app(34, FIREFOX);
        assert!(matches!(
            world.access_with(&as_system, &system),
            Access::Keep(_)
        ));
    }

    #[test]
    fn anything_that_could_not_be_verified_stays_online() {
        let firefox = app(10, FIREFOX);
        let mut world = World::new(std::slice::from_ref(&firefox));
        let unread = world.access_with(&firefox, &Facts::default());
        assert!(matches!(unread, Access::Unsure(_)), "{unread:?}");
        let why = reason(unread);
        assert!(why.starts_with("could not be verified:"), "{why}");
        // Without the session being optimised, nothing can be told apart.
        world.user_session = None;
        assert!(world.kept(&firefox));
        // Nor without a folder.
        world.user_session = Some(1);
        assert!(world.kept(&app(11, "firefox.exe")));
    }

    #[test]
    fn voice_chat_webview2_and_crash_reporters_stay_online() {
        let world = World::new(&[]);
        let discord = app(
            40,
            r"C:\Users\me\AppData\Local\Discord\app-1.0.9\Discord.exe",
        );
        let webview = app(
            41,
            r"C:\Program Files (x86)\Microsoft\EdgeWebView\Application\131.0\msedgewebview2.exe",
        );
        let crash = app(
            42,
            r"C:\Program Files\Epic Games\Launcher\Engine\Binaries\Win64\CrashReportClient.exe",
        );
        assert_eq!(
            reason(world.access(&discord)),
            "discord.exe is kept online: voice chat"
        );
        assert!(reason(world.access(&webview)).contains("WebView2 runtime"));
        assert!(reason(world.access(&crash)).starts_with("game dependency:"));
    }

    #[test]
    fn crash_reporters_and_installers_stay_online_by_name() {
        let world = World::new(&[]);
        let local = r"C:\Users\me\AppData\Local";
        for (file, what) in [
            ("BraveCrashHandler64.exe", "a crash reporter"),
            ("crashpad_handler.exe", "a crash reporter"),
            ("REDEngineErrorReporter.exe", "a crash reporter"),
            ("CodeSetup-stable-c1c08d4b.exe", "an installer"),
            ("CodeSetup-stable-c1c08d4b.tmp", "an installer"),
            ("SteamInstaller.exe", "an installer"),
            ("EpicOnlineServicesInstallHelper.exe", "an installer"),
            ("unins000.exe", "an uninstaller"),
        ] {
            let p = app(60, &format!(r"{local}\Temp\{file}"));
            let why = reason(world.access(&p));
            assert!(why.ends_with(what), "{file}: {why}");
        }
        // Watching for installs is not installing: OMEN is blocked (ADR-031).
        let omen = app(61, r"C:\Program Files\HP\OMEN\OmenInstallMonitor.exe");
        assert_eq!(world.access(&omen), Access::Block);
    }

    #[test]
    fn the_user_can_keep_a_program_online() {
        let firefox = app(10, FIREFOX);
        let mut world = World::new(std::slice::from_ref(&firefox));
        world.keep.add("  Firefox.EXE ");
        world.keep.add(" ");
        assert_eq!(
            reason(world.access(&firefox)),
            "firefox.exe is on your keep-online list"
        );
    }

    #[test]
    fn a_file_is_blocked_only_if_no_process_keeps_it_online() {
        let shared = r"C:\Program Files\Vendor\agent.exe";
        let user = app(50, shared);
        let user2 = app(51, shared);
        let service = info(52, 4, Some(0), shared);
        let firefox = app(10, FIREFOX);
        let firefox2 = app(11, FIREFOX);
        let kernel = info(4, 0, Some(0), "");
        let processes = [user.clone(), user2, firefox, firefox2, service, kernel];
        let world = World::new(&processes);
        let plan = plan(&processes, |_| Facts::ordinary(), &world.ctx(), &world.keep);

        let agent = plan.get(&shared.to_uppercase()).unwrap();
        assert!(!agent.blocked(), "a service runs it too");
        assert_eq!(agent.processes.len(), 3);
        assert!(
            agent
                .keep
                .as_deref()
                .unwrap()
                .starts_with("system or service program:")
        );

        let blocked: Vec<&File> = plan.blocked().collect();
        assert_eq!(blocked.len(), 1);
        assert_eq!(blocked[0].name, "firefox.exe");
        assert_eq!(blocked[0].processes.len(), 2);
        assert_eq!(plan.files().count(), 2, "the kernel has no file");
        assert_eq!(plan.kept().count(), 1);
    }

    #[test]
    fn the_first_reason_to_keep_a_file_is_kept_and_adding_twice_changes_nothing() {
        let firefox = app(10, FIREFOX);
        let mut plan = Plan::new();
        plan.add(&firefox, Access::Block);
        plan.add(&firefox, Access::Keep("first".into()));
        plan.add(&firefox, Access::Keep("second".into()));
        plan.add(&firefox, Access::Block);
        let file = plan.get(FIREFOX).unwrap();
        assert_eq!(file.keep.as_deref(), Some("first"));
        assert_eq!(file.processes, vec![firefox.key]);
    }

    #[test]
    fn a_read_reason_replaces_one_that_was_not_read() {
        let first = app(10, FIREFOX);
        let second = app(11, FIREFOX);
        let mut plan = Plan::new();
        plan.add(&first, Access::Unsure("could not be read".into()));
        let file = plan.get(FIREFOX).unwrap();
        assert!(!file.blocked() && !file.certain);
        assert_eq!(file.unsure, vec![first.key]);
        plan.add(&second, Access::Keep("launcher".into()));
        let file = plan.get(FIREFOX).unwrap();
        assert!(file.certain);
        assert_eq!(file.keep.as_deref(), Some("launcher"));
        assert_eq!(file.unsure, vec![first.key]);
    }

    #[test]
    fn the_built_in_names_are_well_formed_and_not_otherwise_protected() {
        let mut seen = BTreeSet::new();
        for (name, why) in BUILT_IN {
            assert!(
                name.ends_with(".exe") && *name == name.to_lowercase(),
                "{name}"
            );
            assert!(seen.insert(*name), "{name} listed twice");
            assert!(!why.is_empty());
            // A name the protected lists already cover belongs there, not here.
            assert!(
                crate::rules::by_name(name).is_none(),
                "{name} is on the protected lists"
            );
        }
        // Throttling still applies to them: the keep-online list is about the
        // network only.
        let world = World::new(&[]);
        let discord = app(
            40,
            r"C:\Users\me\AppData\Local\Discord\app-1.0.9\Discord.exe",
        );
        assert_eq!(
            classify(&discord, &Facts::ordinary(), &world.ctx())
                .protection()
                .map(|p| p.category),
            None::<Category>
        );
    }

    #[test]
    fn the_user_lists_program_file_names_only() {
        assert_eq!(check_file_name(" Brave.EXE ").unwrap(), "brave.exe");
        for bad in [
            "",
            ".exe",
            "brave",
            "notes.txt",
            r"C:\Apps\brave.exe",
            "../brave.exe",
            "a:b.exe",
            "tab\tname.exe",
        ] {
            assert!(check_file_name(bad).is_err(), "{bad:?} was accepted");
        }
        assert!(check_file_name(&format!("{}.exe", "a".repeat(251))).is_ok());
        assert!(check_file_name(&format!("{}.exe", "a".repeat(252))).is_err());

        let keep = KeepOnline::with_names(&["Brave.exe", "code.exe", "brave.exe"]).unwrap();
        assert_eq!(keep.added().collect::<Vec<_>>(), ["brave.exe", "code.exe"]);
        assert_eq!(
            keep.reason("brave.exe").as_deref(),
            Some("brave.exe is on your keep-online list")
        );
        // One bad name refuses the whole list, so nothing is half applied.
        assert!(KeepOnline::with_names(&["code.exe", r"C:\code.exe"]).is_err());
        let long: Vec<String> = (0..=MAX_KEEP_ONLINE).map(|i| format!("p{i}.exe")).collect();
        assert!(KeepOnline::with_names(&long[..]).is_err());
        assert!(KeepOnline::with_names(&long[..MAX_KEEP_ONLINE]).is_ok());
    }

    const BRAVE_EXE: &str = r"C:\Program Files\BraveSoftware\Brave-Browser\Application\brave.exe";

    #[test]
    fn updaters_lose_the_internet_even_as_services_unless_the_user_keeps_them() {
        let edge = info(
            30,
            600,
            Some(0),
            r"\Device\HarddiskVolume3\Program Files (x86)\Microsoft\EdgeUpdate\MicrosoftEdgeUpdate.exe",
        );
        let brave = app(31, BRAVE_EXE);
        let mut world = World::new(&[edge.clone(), brave.clone()]);
        // A service in session 0 is otherwise kept online.
        let system = Facts {
            account: Some(Account::Windows),
            ..Facts::ordinary()
        };
        assert_eq!(world.access_with(&edge, &system), Access::Block);
        let ctx = world.ctx();
        let only = |p: &ProcessInfo| access_in(Scope::UpdatersOnly, p, &system, &ctx, &world.keep);
        assert_eq!(only(&edge), Access::Block);
        // Holding updates alone leaves every other program online.
        assert!(matches!(only(&brave), Access::Keep(_)));
        // Without its folder, as Windows gives a service's process to a
        // program without administrator rights, there is no path to block.
        let bare = info(32, 600, Some(0), "OfficeClickToRun.exe");
        assert!(matches!(only(&bare), Access::Keep(_)));
        assert!(matches!(world.access_with(&bare, &system), Access::Keep(_)));
        // The user's own list wins.
        world.keep.add("microsoftedgeupdate.exe");
        assert!(matches!(world.access_with(&edge, &system), Access::Keep(_)));
    }

    #[test]
    fn the_updater_names_are_well_formed_and_not_on_the_other_lists() {
        let mut seen = BTreeSet::new();
        for (name, whose) in UPDATERS {
            assert!(
                name.ends_with(".exe") && *name == name.to_lowercase(),
                "{name}"
            );
            assert!(seen.insert(*name), "{name} listed twice");
            assert!(!whose.is_empty());
            assert!(crate::rules::by_name(name).is_none(), "{name} is protected");
            assert!(
                BUILT_IN.iter().all(|(n, _)| n != name),
                "{name} is kept online"
            );
        }
        assert_eq!(
            updater("MicrosoftEdgeUpdate.exe"),
            Some("Microsoft Edge's updater")
        );
        assert_eq!(updater("discord.exe"), None);
    }
}
