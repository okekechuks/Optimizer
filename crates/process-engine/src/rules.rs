//! The protected lists (OPTIMIZATION_SAFETY §3.3).
//!
//! Matching only ever protects. A name or folder in these lists makes a
//! process protected even if it is something else pretending to be it, which
//! is the safe way to be wrong. Names are matched by file name,
//! case-insensitively; prefixes cover vendor families whose helper names
//! vary. The lists are data: adding an entry is cheap, and a wrong entry
//! costs only a missed optimisation.

use crate::category::Category;
use crate::path::ImagePath;

use Category::*;

/// Exact executable file names (lowercase).
const NAMES: &[(&str, Category)] = &[
    // Windows Defender and endpoint protection.
    ("msmpeng.exe", Security),
    ("nissrv.exe", Security),
    ("mpdefendercoreservice.exe", Security),
    ("mpcmdrun.exe", Security),
    ("securityhealthservice.exe", Security),
    ("securityhealthsystray.exe", Security),
    ("securityhealthhost.exe", Security),
    ("smartscreen.exe", Security),
    ("mssense.exe", Security),
    ("sensecncproxy.exe", Security),
    ("senseir.exe", Security),
    ("avastsvc.exe", Security),
    ("avastui.exe", Security),
    ("afwserv.exe", Security),
    ("avgsvc.exe", Security),
    ("avgui.exe", Security),
    ("avguard.exe", Security),
    ("avp.exe", Security),
    ("avpui.exe", Security),
    ("klnagent.exe", Security),
    ("ekrn.exe", Security),
    ("egui.exe", Security),
    ("bdagent.exe", Security),
    ("vsserv.exe", Security),
    ("bdservicehost.exe", Security),
    ("mcshield.exe", Security),
    ("mfemms.exe", Security),
    ("mfevtps.exe", Security),
    ("masvc.exe", Security),
    ("ccsvchst.exe", Security),
    ("mbamservice.exe", Security),
    ("mbam.exe", Security),
    ("mbamtray.exe", Security),
    ("sophosui.exe", Security),
    ("savservice.exe", Security),
    ("sedservice.exe", Security),
    ("csfalconservice.exe", Security),
    ("csfalconcontainer.exe", Security),
    ("sentinelagent.exe", Security),
    ("sentinelservicehost.exe", Security),
    ("wrsa.exe", Security),
    ("pccntmon.exe", Security),
    ("tmbmsrv.exe", Security),
    ("cylancesvc.exe", Security),
    ("xagt.exe", Security),
    // Audio.
    ("audiodg.exe", Audio),
    ("rtkauduservice64.exe", Audio),
    ("ravbg64.exe", Audio),
    ("ravcpl64.exe", Audio),
    ("rtkngui64.exe", Audio),
    ("dolbydax2api.exe", Audio),
    ("dax3api.exe", Audio),
    ("wavessyssvc64.exe", Audio),
    ("wavessvc64.exe", Audio),
    ("intelaudioservice.exe", Audio),
    ("amdnoisesuppression.exe", Audio),
    // Display and graphics.
    ("dwm.exe", Display),
    ("fontdrvhost.exe", Display),
    ("nvcontainer.exe", Display),
    ("nvdisplay.container.exe", Display),
    ("nvsphelper64.exe", Display),
    ("nvcplui.exe", Display),
    ("radeonsoftware.exe", Display),
    ("amdrssrcext.exe", Display),
    ("amdrsserv.exe", Display),
    ("atieclxx.exe", Display),
    ("atiesrxx.exe", Display),
    ("cncmd.exe", Display),
    ("igfxem.exe", Display),
    ("igfxhk.exe", Display),
    ("igfxtray.exe", Display),
    ("igfxcuiservice.exe", Display),
    ("igcc.exe", Display),
    ("msiafterburner.exe", Display),
    ("rtss.exe", Display),
    ("encoderserver.exe", Display),
    // Keyboard, mouse, controllers, accessibility.
    ("ctfmon.exe", Input),
    ("textinputhost.exe", Input),
    ("osk.exe", Input),
    ("narrator.exe", Input),
    ("magnify.exe", Input),
    ("atbroker.exe", Input),
    ("voiceaccess.exe", Input),
    ("lghub.exe", Input),
    ("lghub_agent.exe", Input),
    ("lghub_system_tray.exe", Input),
    ("lghub_updater.exe", Input),
    ("lcore.exe", Input),
    ("ds4windows.exe", Input),
    ("joytokey.exe", Input),
    ("hidhide.exe", Input),
    ("hidhidecli.exe", Input),
    ("hidhidewatchdog.exe", Input),
    ("tabtip.exe", Input),
    ("gameinputredistservice.exe", Input),
    ("gameinputrawinputproxy.exe", Input),
    // Networking.
    ("openvpn.exe", Networking),
    ("openvpnserv.exe", Networking),
    ("openvpn-gui.exe", Networking),
    ("wireguard.exe", Networking),
    ("wg.exe", Networking),
    ("tailscaled.exe", Networking),
    ("tailscale-ipn.exe", Networking),
    ("mullvad-daemon.exe", Networking),
    ("mullvad-vpn.exe", Networking),
    ("surfsharkservice.exe", Networking),
    ("surfshark.exe", Networking),
    ("pia-service.exe", Networking),
    ("pia-client.exe", Networking),
    ("warp-svc.exe", Networking),
    ("warp-cli.exe", Networking),
    ("hamachi-2.exe", Networking),
    ("hamachi-2-ui.exe", Networking),
    ("dnscrypt-proxy.exe", Networking),
    ("cloudflared.exe", Networking),
    ("adguardsvc.exe", Networking),
    ("killernetworkservice.exe", Networking),
    ("rtkbtmanserv.exe", Networking),
    ("ibtsiva.exe", Networking),
    // Storage.
    ("vds.exe", Storage),
    ("vssvc.exe", Storage),
    ("iastoricon.exe", Storage),
    ("rstmwservice.exe", Storage),
    ("iastorafsservice.exe", Storage),
    ("iastordatamgrsvc.exe", Storage),
    // Drivers and vendor utilities.
    ("wudfhost.exe", Driver),
    ("esrv.exe", Driver),
    ("esrv_svc.exe", Driver),
    ("dptf_helper.exe", Driver),
    ("ipf_uf.exe", Driver),
    ("ipfsvc.exe", Driver),
    ("lms.exe", Driver),
    ("jhi_service.exe", Driver),
    ("atkexcomsvc.exe", Driver),
    // Anti-cheat.
    ("easyanticheat.exe", AntiCheat),
    ("easyanticheat_eos.exe", AntiCheat),
    ("easyanticheat_launcher.exe", AntiCheat),
    ("beservice.exe", AntiCheat),
    ("beservice_x64.exe", AntiCheat),
    ("vgc.exe", AntiCheat),
    ("vgtray.exe", AntiCheat),
    ("npggsvc.exe", AntiCheat),
    ("xhunter1.exe", AntiCheat),
    // Game launchers and store clients.
    ("steam.exe", Launcher),
    ("steamwebhelper.exe", Launcher),
    ("steamservice.exe", Launcher),
    ("epicgameslauncher.exe", Launcher),
    ("epicwebhelper.exe", Launcher),
    ("battle.net.exe", Launcher),
    ("origin.exe", Launcher),
    ("originwebhelperservice.exe", Launcher),
    ("eadesktop.exe", Launcher),
    ("eabackgroundservice.exe", Launcher),
    ("ealauncher.exe", Launcher),
    ("galaxyclient.exe", Launcher),
    ("galaxycommunication.exe", Launcher),
    ("upc.exe", Launcher),
    ("ubisoftconnect.exe", Launcher),
    ("uplaywebcore.exe", Launcher),
    ("uplayservice.exe", Launcher),
    ("ubisoftgamelauncher.exe", Launcher),
    ("riotclientservices.exe", Launcher),
    ("riotclientux.exe", Launcher),
    ("leagueclient.exe", Launcher),
    ("leagueclientux.exe", Launcher),
    ("rockstarservice.exe", Launcher),
    ("xboxpcapp.exe", Launcher),
    ("gamingservices.exe", Launcher),
    ("gamingservicesnet.exe", Launcher),
    ("xboxservice.exe", Launcher),
    ("eosoverlayrenderer-win64-shipping.exe", Launcher),
    ("epiconlineservicesuserhelper.exe", Launcher),
    // This product.
    ("game-optimizer.exe", Product),
    ("game-optimizer-service.exe", Product),
];

/// File name prefixes (lowercase, at least five characters) for vendor
/// families.
const PREFIXES: &[(&str, Category)] = &[
    ("nahimic", Audio),
    ("voicemeeter", Audio),
    ("nvidia", Display),
    ("logioptions", Input),
    ("razer", Input),
    ("rzsdk", Input),
    ("corsair", Input),
    ("steelseries", Input),
    ("autohotkey", Input),
    ("rewasd", Input),
    ("nordvpn", Networking),
    ("protonvpn", Networking),
    ("expressvpn", Networking),
    ("cyberghost", Networking),
    ("windscribe", Networking),
    ("zerotier", Networking),
    ("killer", Networking),
    ("armoury", Driver),
    ("dragoncenter", Driver),
    ("msicenter", Driver),
    // HP OMEN Gaming Hub and Command Center, which installs as a packaged
    // app under WindowsApps, where the vendor folder rule does not reach.
    ("hp.omen", Driver),
    ("omencommandcenter", Driver),
    ("easyanticheat", AntiCheat),
    ("battleye", AntiCheat),
    ("eaanticheat", AntiCheat),
    ("pnkbstr", AntiCheat),
    ("sguard", AntiCheat),
    ("xigncode", AntiCheat),
    ("faceit", AntiCheat),
];

/// File name endings (before `.exe`) that game builds use when they run
/// under anti-cheat, such as `FortniteClient-Win64-Shipping_EAC_EOS.exe`.
/// Such a client is guarded by its anti-cheat and is never touched, whether
/// or not the game is in the user's list.
const ANTI_CHEAT_SUFFIXES: &[&str] = &["_eac", "_eac_eos", "_be", "_battleye"];

/// Vendor folders directly under `Program Files`, `Program Files (x86)` or
/// `ProgramData` (lowercase).
const VENDOR_FOLDERS: &[(&str, Category)] = &[
    ("windows defender", Security),
    ("windows defender advanced threat protection", Security),
    ("avast software", Security),
    ("avg", Security),
    ("avira", Security),
    ("bitdefender", Security),
    ("crowdstrike", Security),
    ("eset", Security),
    ("f-secure", Security),
    ("kaspersky lab", Security),
    ("malwarebytes", Security),
    ("mcafee", Security),
    ("norton", Security),
    ("norton security", Security),
    ("sentinelone", Security),
    ("sophos", Security),
    ("symantec", Security),
    ("trend micro", Security),
    ("webroot", Security),
    ("realtek", Audio),
    ("waves audio", Audio),
    ("dolby", Audio),
    ("nahimic", Audio),
    ("nvidia corporation", Display),
    ("nvidia", Display),
    ("amd", Display),
    ("ati technologies", Display),
    ("intel", Driver),
    ("logitech", Input),
    ("logi", Input),
    ("razer", Input),
    ("corsair", Input),
    ("steelseries", Input),
    ("nordvpn", Networking),
    ("protonvpn", Networking),
    ("openvpn", Networking),
    ("wireguard", Networking),
    ("tailscale", Networking),
    ("mullvad vpn", Networking),
    ("expressvpn", Networking),
    ("surfshark", Networking),
    ("windscribe", Networking),
    ("cloudflare", Networking),
    ("zerotier", Networking),
    ("logmein hamachi", Networking),
    ("asus", Driver),
    ("armoury crate", Driver),
    ("msi", Driver),
    ("hp", Driver),
];

/// Folder names anywhere in the path that mark anti-cheat software, which
/// usually lives inside the game's own folder.
const ANTI_CHEAT_FOLDERS: &[&str] = &[
    "easyanticheat",
    "easyanticheat_eos",
    "battleye",
    "xigncode",
    "xigncode3",
    "gameguard",
    "riot vanguard",
    "punkbuster",
    "anticheatexpert",
];

/// What the file name alone says.
pub fn by_name(file: &str) -> Option<(Category, String)> {
    if let Some(&(name, category)) = NAMES.iter().find(|(name, _)| *name == file) {
        return Some((category, format!("{name} is on the protected list")));
    }
    if let Some(stem) = file.strip_suffix(".exe")
        && ANTI_CHEAT_SUFFIXES.iter().any(|s| stem.ends_with(s))
    {
        return Some((
            AntiCheat,
            format!("{file} is a game client run under anti-cheat"),
        ));
    }
    PREFIXES
        .iter()
        .find(|(prefix, _)| file.starts_with(prefix))
        .map(|&(prefix, category)| {
            (
                category,
                format!("{file} belongs to the {prefix} {} family", category.label()),
            )
        })
}

/// What the folder says.
pub fn by_folder(path: &ImagePath) -> Option<(Category, String)> {
    for folder in ANTI_CHEAT_FOLDERS {
        if path.has_folder(folder) {
            return Some((AntiCheat, format!("it runs from an {folder} folder")));
        }
    }
    let (vendor, below) = path.vendor_folder()?;
    // Defender keeps its engine in ProgramData\Microsoft\Windows Defender.
    let key = match (vendor, below) {
        ("microsoft", Some(sub)) if sub.starts_with("windows defender") => sub,
        _ => vendor,
    };
    VENDOR_FOLDERS
        .iter()
        .find(|(folder, _)| *folder == key)
        .map(|&(folder, category)| {
            (
                category,
                format!(
                    "it runs from the {folder} program folder ({})",
                    category.label()
                ),
            )
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn the_lists_are_well_formed() {
        let mut seen = HashSet::new();
        for (name, _) in NAMES {
            assert!(name.ends_with(".exe"), "{name}");
            assert_eq!(*name, name.to_lowercase(), "{name}");
            assert!(seen.insert(*name), "{name} listed twice");
        }
        for (prefix, _) in PREFIXES {
            assert!(prefix.len() >= 5, "{prefix} is too short for a prefix");
            assert_eq!(*prefix, prefix.to_lowercase());
        }
        for (folder, _) in VENDOR_FOLDERS {
            assert_eq!(*folder, folder.to_lowercase());
        }
        for folder in ANTI_CHEAT_FOLDERS {
            assert_eq!(*folder, folder.to_lowercase());
        }
        for suffix in ANTI_CHEAT_SUFFIXES {
            assert!(suffix.starts_with('_') && *suffix == suffix.to_lowercase());
        }
    }

    #[test]
    fn names_and_prefixes_match() {
        assert_eq!(by_name("msmpeng.exe").unwrap().0, Security);
        assert_eq!(by_name("audiodg.exe").unwrap().0, Audio);
        assert_eq!(by_name("nahimicsvc64.exe").unwrap().0, Audio);
        assert_eq!(by_name("razer synapse service.exe").unwrap().0, Input);
        assert_eq!(by_name("easyanticheat_eos_setup.exe").unwrap().0, AntiCheat);
        assert_eq!(by_name("steam.exe").unwrap().0, Launcher);
        assert_eq!(by_name("gameinputredistservice.exe").unwrap().0, Input);
        assert_eq!(by_name("tabtip.exe").unwrap().0, Input);
        assert_eq!(by_name("xboxservice.exe").unwrap().0, Launcher);
        assert_eq!(by_name("hp.omen.omencommandcenter.exe").unwrap().0, Driver);
        assert_eq!(
            by_name("omencommandcenterbackground.exe").unwrap().0,
            Driver
        );
        for client in [
            "fortniteclient-win64-shipping_eac_eos.exe",
            "fortniteclient-win64-shipping_eac.exe",
            "game_be.exe",
            "game_battleye.exe",
        ] {
            assert_eq!(by_name(client).unwrap().0, AntiCheat, "{client}");
        }
        // Only as the ending of the name.
        assert!(by_name("game_beta.exe").is_none());
        assert!(by_name("eac_tool_x.exe").is_none());
        assert!(by_name("notepad.exe").is_none());
        assert!(by_name("").is_none());
    }

    #[test]
    fn folders_match() {
        let folder = |p| by_folder(&ImagePath::parse(p)).map(|(c, _)| c);
        assert_eq!(
            folder(r"\Device\HarddiskVolume3\Program Files\Windows Defender\MpCmdRun.exe"),
            Some(Security)
        );
        assert_eq!(
            folder(r"C:\ProgramData\Microsoft\Windows Defender\Platform\4.18.1\MsMpEng.exe"),
            Some(Security)
        );
        assert_eq!(
            folder(r"C:\Program Files\NVIDIA Corporation\NVIDIA app\CEF\x.exe"),
            Some(Display)
        );
        assert_eq!(
            folder(r"D:\Games\Foo\EasyAntiCheat\anything.exe"),
            Some(AntiCheat)
        );
        assert_eq!(
            folder(r"C:\Program Files\AntiCheatExpert\ACE-Service64.exe"),
            Some(AntiCheat)
        );
        assert_eq!(
            folder(r"C:\Program Files\HP\Overlay\OverlayHelper.exe"),
            Some(Driver)
        );
        // Ordinary programs and games are not matched.
        assert_eq!(
            folder(r"C:\Program Files\Mozilla Firefox\firefox.exe"),
            None
        );
        assert_eq!(folder(r"D:\Games\Foo\foo.exe"), None);
        assert_eq!(folder(r"C:\ProgramData\Microsoft\OneDrive\x.exe"), None);
        // Vendor names only count directly under a program folder.
        assert_eq!(folder(r"D:\Games\AMD\foo.exe"), None);
    }
}
