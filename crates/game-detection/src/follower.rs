//! Follows the game an optimisation session is for (ADR-017).
//!
//! The session attaches to the first profiled game it sees running. If
//! several are running at once, it waits until one of them is in the
//! foreground and takes that one (ADR-018). It never switches afterwards.
//! Once that
//! game has had no running process for the grace period, the session should
//! be restored. The grace period covers games that restart themselves or
//! hand over between executables. Foreground context never ends a session.

use std::time::{Duration, Instant};

use crate::identity::ProcessKey;
use crate::profile::{GameMatch, ProfileSet};
use crate::tracker::ProcessTracker;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FollowedGame {
    pub id: String,
    pub display_name: String,
    pub running: bool,
    /// One of the game's processes owns the foreground window.
    pub foreground: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FollowUpdate {
    /// The followed game, or whether it is running or in the foreground,
    /// changed.
    pub changed: bool,
    /// The game was chosen because it was in the foreground.
    pub chosen_by_foreground: bool,
    /// Whether the follower is waiting for one of several running games to
    /// come to the foreground changed.
    pub choosing_changed: bool,
    /// The game has been gone for the whole grace period.
    pub restore_due: bool,
}

#[derive(Debug)]
pub struct GameFollower {
    grace: Duration,
    game: Option<FollowedGame>,
    gone_since: Option<Instant>,
    /// Several listed games run and none is in the foreground yet.
    choosing: bool,
}

impl GameFollower {
    pub fn new(grace: Duration) -> Self {
        Self {
            grace,
            game: None,
            gone_since: None,
            choosing: false,
        }
    }

    /// Several listed games are running and the follower waits for one of
    /// them to come to the foreground before choosing.
    pub fn choosing(&self) -> bool {
        self.choosing
    }

    pub fn game(&self) -> Option<&FollowedGame> {
        self.game.as_ref()
    }

    /// When the session should be restored if the game does not come back.
    pub fn restore_deadline(&self) -> Option<Instant> {
        self.gone_since.map(|since| since + self.grace)
    }

    /// Re-evaluates after the tracker or the foreground changed, or when the
    /// deadline passes. `foreground` is the checked foreground process
    /// (`ForegroundReport::resolve`), if any.
    pub fn update(
        &mut self,
        profiles: &ProfileSet,
        tracker: &ProcessTracker,
        foreground: Option<ProcessKey>,
        now: Instant,
    ) -> FollowUpdate {
        let running = profiles.running(tracker);
        let in_foreground =
            |m: &GameMatch| foreground.is_some_and(|key| m.game.iter().any(|p| p.key == key));
        let mut update = FollowUpdate::default();
        let Some(game) = self.game.as_mut() else {
            // One game: follow it. Several: only the one in the foreground,
            // since the newest is not necessarily the one being played.
            let chosen = match running.as_slice() {
                [only] => Some(only),
                several => several.iter().find(|m| in_foreground(m)),
            };
            if let Some(m) = chosen {
                let foreground = in_foreground(m);
                self.game = Some(FollowedGame {
                    id: m.profile.id.clone(),
                    display_name: m.profile.display_name.clone(),
                    running: true,
                    foreground,
                });
                update.changed = true;
                update.chosen_by_foreground = running.len() > 1;
            }
            let choosing = self.game.is_none() && running.len() > 1;
            update.choosing_changed = choosing != self.choosing;
            self.choosing = choosing;
            return update;
        };
        let current = running.iter().find(|m| m.profile.id == game.id);
        let is_running = current.is_some();
        let is_foreground = current.is_some_and(in_foreground);
        if (is_running, is_foreground) != (game.running, game.foreground) {
            game.running = is_running;
            game.foreground = is_foreground;
            update.changed = true;
        }
        if is_running {
            self.gone_since = None;
        } else {
            let since = *self.gone_since.get_or_insert(now);
            update.restore_due = now.duration_since(since) >= self.grace;
        }
        update
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::identity::info;

    const GRACE: Duration = Duration::from_secs(30);

    fn profiles() -> ProfileSet {
        ProfileSet::from_json(
            r#"{"schema_version":1,"profiles":[
                {"id":"racer","display_name":"Racer","executables":["racer.exe"]},
                {"id":"shooter","display_name":"Shooter","executables":["shooter.exe"]}]}"#,
        )
        .unwrap()
    }

    #[test]
    fn nothing_to_follow_until_a_game_runs() {
        let (p, mut t, now) = (profiles(), ProcessTracker::new(), Instant::now());
        let mut f = GameFollower::new(GRACE);
        t.apply_start(info(1, 10, 0, "notepad.exe"));
        assert_eq!(f.update(&p, &t, None, now), FollowUpdate::default());
        assert!(f.game().is_none());

        t.apply_start(info(2, 20, 0, "racer.exe"));
        assert!(f.update(&p, &t, None, now).changed);
        assert_eq!(f.game().unwrap().id, "racer");
        assert!(f.restore_deadline().is_none());
    }

    #[test]
    fn restore_is_due_only_after_the_grace_period() {
        let (p, mut t, start) = (profiles(), ProcessTracker::new(), Instant::now());
        let mut f = GameFollower::new(GRACE);
        let racer = info(2, 20, 0, "racer.exe");
        t.apply_start(racer.clone());
        f.update(&p, &t, None, start);

        t.apply_stop(racer.key, &racer.image);
        let gone = f.update(&p, &t, None, start);
        assert!(gone.changed && !gone.restore_due);
        assert!(!f.game().unwrap().running);
        assert_eq!(f.restore_deadline(), Some(start + GRACE));

        assert!(
            !f.update(&p, &t, None, start + GRACE - Duration::from_secs(1))
                .restore_due
        );
        assert!(f.update(&p, &t, None, start + GRACE).restore_due);
    }

    #[test]
    fn a_game_that_comes_back_cancels_the_restore() {
        let (p, mut t, start) = (profiles(), ProcessTracker::new(), Instant::now());
        let mut f = GameFollower::new(GRACE);
        let first = info(2, 20, 0, "racer.exe");
        t.apply_start(first.clone());
        f.update(&p, &t, None, start);
        t.apply_stop(first.key, &first.image);
        f.update(&p, &t, None, start);

        t.apply_start(info(3, 30, 0, "racer.exe"));
        let back = f.update(&p, &t, None, start + Duration::from_secs(5));
        assert!(back.changed && !back.restore_due);
        assert!(f.game().unwrap().running);
        assert!(f.restore_deadline().is_none());
    }

    #[test]
    fn follows_the_first_game_and_does_not_switch() {
        let (p, mut t, now) = (profiles(), ProcessTracker::new(), Instant::now());
        let mut f = GameFollower::new(GRACE);
        t.apply_start(info(2, 20, 0, "racer.exe"));
        f.update(&p, &t, None, now);
        assert_eq!(f.game().unwrap().id, "racer");

        // Shooter starting later does not take over, even in the foreground.
        let shooter = info(3, 30, 0, "shooter.exe");
        t.apply_start(shooter.clone());
        assert!(!f.update(&p, &t, Some(shooter.key), now).changed);
        assert_eq!(f.game().unwrap().id, "racer");
    }

    #[test]
    fn several_running_games_wait_for_the_foreground() {
        let (p, mut t, now) = (profiles(), ProcessTracker::new(), Instant::now());
        let mut f = GameFollower::new(GRACE);
        let racer = info(2, 20, 0, "racer.exe");
        t.apply_start(racer.clone());
        t.apply_start(info(3, 30, 0, "shooter.exe")); // newer, but not played
        let notepad = info(4, 40, 0, "notepad.exe");
        t.apply_start(notepad.clone());

        // Nothing listed in the foreground (the optimizer window, say): wait.
        let waiting = f.update(&p, &t, Some(notepad.key), now);
        assert!(!waiting.changed && waiting.choosing_changed);
        assert!(f.game().is_none() && f.choosing());

        let chosen = f.update(&p, &t, Some(racer.key), now);
        assert!(chosen.changed && chosen.chosen_by_foreground && chosen.choosing_changed);
        assert!(!f.choosing());
        let game = f.game().unwrap();
        assert_eq!((game.id.as_str(), game.foreground), ("racer", true));
    }

    #[test]
    fn waiting_ends_when_only_one_game_is_left() {
        let (p, mut t, now) = (profiles(), ProcessTracker::new(), Instant::now());
        let mut f = GameFollower::new(GRACE);
        let racer = info(2, 20, 0, "racer.exe");
        t.apply_start(racer.clone());
        t.apply_start(info(3, 30, 0, "shooter.exe"));
        f.update(&p, &t, None, now);
        assert!(f.choosing());

        t.apply_stop(racer.key, &racer.image);
        let update = f.update(&p, &t, None, now);
        assert!(update.changed && !update.chosen_by_foreground);
        assert_eq!(f.game().unwrap().id, "shooter");
        assert!(!f.choosing());
    }

    #[test]
    fn foreground_is_tracked_but_never_switches_or_ends_the_session() {
        let (p, mut t, start) = (profiles(), ProcessTracker::new(), Instant::now());
        let mut f = GameFollower::new(GRACE);
        let racer = info(2, 20, 0, "racer.exe");
        let shooter = info(3, 30, 0, "shooter.exe");
        t.apply_start(racer.clone());
        f.update(&p, &t, None, start);
        assert!(!f.game().unwrap().foreground);

        assert!(f.update(&p, &t, Some(racer.key), start).changed);
        assert!(f.game().unwrap().foreground);

        // Another listed game in the foreground: no switch, racer loses it.
        t.apply_start(shooter.clone());
        assert!(f.update(&p, &t, Some(shooter.key), start).changed);
        let game = f.game().unwrap();
        assert_eq!((game.id.as_str(), game.foreground), ("racer", false));

        // Losing the foreground for longer than the grace period changes nothing.
        let later = f.update(&p, &t, Some(shooter.key), start + GRACE * 3);
        assert!(!later.changed && !later.restore_due);
        assert!(f.restore_deadline().is_none());

        // Only the game's exit starts the countdown.
        t.apply_stop(racer.key, &racer.image);
        let gone = f.update(&p, &t, Some(racer.key), start);
        assert!(gone.changed && !f.game().unwrap().running && !f.game().unwrap().foreground);
    }
}
