//! Follows the game an optimisation session is for (ADR-017).
//!
//! The session attaches to the first profiled game it sees running (the
//! most recently started, if several are). Once that game has had no
//! running process for the grace period, the session should be restored.
//! The grace period covers games that restart themselves or hand over
//! between executables.

use std::time::{Duration, Instant};

use crate::profile::ProfileSet;
use crate::tracker::ProcessTracker;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FollowedGame {
    pub id: String,
    pub display_name: String,
    pub running: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FollowUpdate {
    /// The followed game, or whether it is running, changed.
    pub changed: bool,
    /// The game has been gone for the whole grace period.
    pub restore_due: bool,
}

#[derive(Debug)]
pub struct GameFollower {
    grace: Duration,
    game: Option<FollowedGame>,
    gone_since: Option<Instant>,
}

impl GameFollower {
    pub fn new(grace: Duration) -> Self {
        Self {
            grace,
            game: None,
            gone_since: None,
        }
    }

    pub fn game(&self) -> Option<&FollowedGame> {
        self.game.as_ref()
    }

    /// When the session should be restored if the game does not come back.
    pub fn restore_deadline(&self) -> Option<Instant> {
        self.gone_since.map(|since| since + self.grace)
    }

    /// Re-evaluates after the tracker changed, or when the deadline passes.
    pub fn update(
        &mut self,
        profiles: &ProfileSet,
        tracker: &ProcessTracker,
        now: Instant,
    ) -> FollowUpdate {
        let running = profiles.running(tracker);
        let mut update = FollowUpdate::default();
        let Some(game) = self.game.as_mut() else {
            let newest = running
                .iter()
                .max_by_key(|m| m.game.last().map(|p| (p.key.create_time, p.key.pid)));
            if let Some(m) = newest {
                self.game = Some(FollowedGame {
                    id: m.profile.id.clone(),
                    display_name: m.profile.display_name.clone(),
                    running: true,
                });
                update.changed = true;
            }
            return update;
        };
        let is_running = running.iter().any(|m| m.profile.id == game.id);
        if is_running != game.running {
            game.running = is_running;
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
        assert_eq!(f.update(&p, &t, now), FollowUpdate::default());
        assert!(f.game().is_none());

        t.apply_start(info(2, 20, 0, "racer.exe"));
        assert!(f.update(&p, &t, now).changed);
        assert_eq!(f.game().unwrap().id, "racer");
        assert!(f.restore_deadline().is_none());
    }

    #[test]
    fn restore_is_due_only_after_the_grace_period() {
        let (p, mut t, start) = (profiles(), ProcessTracker::new(), Instant::now());
        let mut f = GameFollower::new(GRACE);
        let racer = info(2, 20, 0, "racer.exe");
        t.apply_start(racer.clone());
        f.update(&p, &t, start);

        t.apply_stop(racer.key, &racer.image);
        let gone = f.update(&p, &t, start);
        assert!(gone.changed && !gone.restore_due);
        assert!(!f.game().unwrap().running);
        assert_eq!(f.restore_deadline(), Some(start + GRACE));

        assert!(
            !f.update(&p, &t, start + GRACE - Duration::from_secs(1))
                .restore_due
        );
        assert!(f.update(&p, &t, start + GRACE).restore_due);
    }

    #[test]
    fn a_game_that_comes_back_cancels_the_restore() {
        let (p, mut t, start) = (profiles(), ProcessTracker::new(), Instant::now());
        let mut f = GameFollower::new(GRACE);
        let first = info(2, 20, 0, "racer.exe");
        t.apply_start(first.clone());
        f.update(&p, &t, start);
        t.apply_stop(first.key, &first.image);
        f.update(&p, &t, start);

        t.apply_start(info(3, 30, 0, "racer.exe"));
        let back = f.update(&p, &t, start + Duration::from_secs(5));
        assert!(back.changed && !back.restore_due);
        assert!(f.game().unwrap().running);
        assert!(f.restore_deadline().is_none());
    }

    #[test]
    fn follows_the_newest_game_and_does_not_switch() {
        let (p, mut t, now) = (profiles(), ProcessTracker::new(), Instant::now());
        let mut f = GameFollower::new(GRACE);
        t.apply_start(info(2, 20, 0, "racer.exe"));
        t.apply_start(info(3, 30, 0, "shooter.exe"));
        f.update(&p, &t, now);
        assert_eq!(f.game().unwrap().id, "shooter");

        // Racer starting again later does not take over the session.
        t.apply_start(info(4, 40, 0, "racer.exe"));
        assert!(!f.update(&p, &t, now).changed);
        assert_eq!(f.game().unwrap().id, "shooter");
    }
}
