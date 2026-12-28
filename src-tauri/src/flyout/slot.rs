//! Hands the newest state to the flyout thread. A held key must never leave it a backlog.
use crate::audio::VolumeState;
use crate::media::MediaState;
use crate::mixer::AppVolume;

#[derive(Clone, Debug, PartialEq)]
pub enum Show {
    Volume(VolumeState),
    Lock {
        caps: bool,
        on: bool,
    },
    /// The volume right now. Never brings up the flyout.
    VolumeInfo(VolumeState),
    /// Brings up the current media.
    Media,
    /// The same, whatever the settings say: the user clicked for it.
    MediaAsked,
    /// The same, because the next track started by itself.
    NextTrack,
    /// What is playing now, or None without a session. Never brings up the flyout by itself.
    MediaInfo(Option<MediaState>),
    /// The volume of each program. Never brings up the flyout.
    MixerInfo(Vec<AppVolume>),
}

#[derive(Default)]
pub struct Slot(Vec<Show>);

impl Slot {
    pub const fn new() -> Self {
        Slot(Vec::new())
    }
    /// True when the flyout thread must be woken: nothing was waiting yet.
    pub fn store(&mut self, show: Show) -> bool {
        let wake = self.0.is_empty();
        self.0.retain(|s| std::mem::discriminant(s) != std::mem::discriminant(&show));
        self.0.push(show);
        wake
    }
    /// Oldest first, at most one per kind.
    pub fn take(&mut self) -> Vec<Show> {
        std::mem::take(&mut self.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn volume(percent: u8) -> Show {
        Show::Volume(VolumeState { percent, muted: false })
    }

    #[test]
    fn a_burst_wakes_once_and_leaves_only_the_latest() {
        let mut slot = Slot::default();
        let wakes = (0..100).filter(|n| slot.store(volume(*n))).count();
        assert_eq!(wakes, 1);
        assert_eq!(slot.take(), vec![volume(99)]);
        assert_eq!(slot.take(), vec![]);
        assert!(slot.store(volume(1)));
    }

    #[test]
    fn kinds_do_not_replace_each_other_and_the_newest_comes_last() {
        let mut slot = Slot::default();
        let caps = Show::Lock { caps: true, on: true };
        slot.store(volume(1));
        slot.store(caps.clone());
        slot.store(volume(2));
        assert_eq!(slot.take(), vec![caps, volume(2)]);
    }
}
