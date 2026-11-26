//! Single-threaded arbitration between hotkey delivery and owner replacement.

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Visibility {
    AwaitingCommit { pending_press: bool },
    Idle,
    Opening,
    Open,
    Released,
}

impl Visibility {
    /// True means the caller should queue exactly one AppKit presentation.
    pub fn press(&mut self) -> bool {
        match self {
            Self::AwaitingCommit { pending_press } => *pending_press = true,
            Self::Idle => {
                *self = Self::Opening;
                return true;
            }
            Self::Opening | Self::Open | Self::Released => {}
        }
        false
    }

    pub fn commit(&mut self) -> bool {
        let Self::AwaitingCommit { pending_press } = *self else {
            return false;
        };
        *self = Self::Idle;
        pending_press && self.press()
    }

    pub fn finish_open(&mut self, focused: bool) {
        if *self == Self::Opening {
            *self = if focused { Self::Open } else { Self::Idle };
        }
    }

    pub fn dismiss(&mut self) -> bool {
        if *self != Self::Open {
            return false;
        }
        *self = Self::Idle;
        true
    }

    pub fn release_if_idle<E>(
        &mut self,
        unregister: impl FnOnce() -> Result<(), E>,
    ) -> Result<bool, E> {
        if *self != Self::Idle {
            return Ok(false);
        }
        unregister()?;
        *self = Self::Released;
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::Visibility;

    #[test]
    fn press_received_while_warming_vetoes_release_even_before_appkit_presents() {
        let mut state = Visibility::Open;
        assert!(state.dismiss());
        assert!(state.press());
        assert!(!state.press());
        assert_eq!(
            state.release_if_idle(|| panic!("must not unregister")),
            Ok::<_, ()>(false)
        );
        state.finish_open(true);
        assert_eq!(
            state.release_if_idle(|| panic!("must not unregister")),
            Ok::<_, ()>(false)
        );
        assert!(state.dismiss());
        assert_eq!(state.release_if_idle(|| Ok(())), Ok::<_, ()>(true));
        assert!(!state.press());
    }

    #[test]
    fn spec_016_native_opening_wait_vetoes_retirement_until_key_or_timeout() {
        let mut state = Visibility::Idle;
        assert!(state.press());
        assert!(!state.press());
        assert!(!state.dismiss());
        assert_eq!(state.release_if_idle(|| unreachable!()), Ok::<_, ()>(false));
        state.finish_open(false); // Focus deadline expired; no visible session survives.
        assert!(state.press());
        state.finish_open(true); // AppKit became key and the editor is ready.
        assert_eq!(state, Visibility::Open);
        assert!(state.dismiss());
        assert_eq!(state.release_if_idle(|| Ok(())), Ok::<_, ()>(true));
    }

    #[test]
    fn successor_coalesces_presses_without_opening_until_commit() {
        let mut state = Visibility::AwaitingCommit {
            pending_press: false,
        };
        assert!(!state.press());
        assert!(!state.press());
        assert!(state.commit());
        assert_eq!(state, Visibility::Opening);
        assert!(!state.commit());
        state.finish_open(false);
        assert_eq!(state, Visibility::Idle);
    }

    #[test]
    fn unregister_failure_leaves_incumbent_available_and_dismissal_is_idempotent() {
        let mut state = Visibility::AwaitingCommit {
            pending_press: false,
        };
        assert!(!state.commit());
        assert_eq!(state.release_if_idle(|| Err("busy")), Err("busy"));
        assert!(state.press());
        state.finish_open(true);
        assert!(state.dismiss());
        assert!(!state.dismiss());
    }
}
