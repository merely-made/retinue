use postilion::control::verified::CommitToken;

pub trait CommitTokenHolder {
    fn keep(&mut self, token: CommitToken);
    fn release(&mut self) -> Option<CommitToken>;
    fn discard(&mut self);
}

#[derive(Default)]
pub struct InMemoryTokenHolder {
    token: Option<CommitToken>,
}

impl InMemoryTokenHolder {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn holds(&self) -> bool {
        self.token.is_some()
    }
}

impl CommitTokenHolder for InMemoryTokenHolder {
    fn keep(&mut self, token: CommitToken) {
        self.token = Some(token);
    }

    fn release(&mut self) -> Option<CommitToken> {
        self.token.take()
    }

    fn discard(&mut self) {
        self.token = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use radio_hand::control::COMMIT_TOKEN_LEN;

    #[test]
    fn keeping_zeroes_the_source_and_release_hands_it_out_once() {
        let mut source = [0xA7; COMMIT_TOKEN_LEN];
        let mut holder = InMemoryTokenHolder::new();
        holder.keep(CommitToken::take_from(&mut source));
        assert_eq!(source, [0; COMMIT_TOKEN_LEN]);
        assert!(holder.holds());
        assert_eq!(
            holder.release().unwrap().expose(),
            &[0xA7; COMMIT_TOKEN_LEN]
        );
        assert!(holder.release().is_none());
        holder.keep(CommitToken::take_from(&mut [1; COMMIT_TOKEN_LEN]));
        holder.discard();
        assert!(!holder.holds());
    }
}
