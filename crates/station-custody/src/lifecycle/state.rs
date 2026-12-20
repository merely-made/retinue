use std::fs::OpenOptions;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

pub trait ControllerState {
    fn reserve_counter(&mut self) -> io::Result<u64>;
    fn reserve_sequence(&mut self) -> io::Result<u64>;
}

#[derive(serde::Serialize, serde::Deserialize, Clone, Copy, PartialEq, Eq, Debug)]
struct Spent {
    last_used: u64,
}

pub struct FileControllerState {
    root: PathBuf,
}

impl FileControllerState {
    pub fn new(authority_root: impl Into<PathBuf>) -> Self {
        Self {
            root: authority_root.into(),
        }
    }

    pub fn counter_path(&self) -> PathBuf {
        self.root.join("first-owner-controller-counter.json")
    }

    pub fn sequence_path(&self) -> PathBuf {
        self.root.join("first-owner-controller-sequence.json")
    }
}

impl ControllerState for FileControllerState {
    fn reserve_counter(&mut self) -> io::Result<u64> {
        reserve(&self.counter_path(), "counter")
    }

    fn reserve_sequence(&mut self) -> io::Result<u64> {
        reserve(&self.sequence_path(), "mutation sequence")
    }
}

fn reserve(path: &Path, what: &str) -> io::Result<u64> {
    let last_used = match std::fs::read_to_string(path) {
        Ok(text) => {
            serde_json::from_str::<Spent>(&text)
                .map_err(|error| {
                    io::Error::new(
                        io::ErrorKind::InvalidData,
                        format!(
                            "invalid first-owner controller {what} at {}: {error}",
                            path.display()
                        ),
                    )
                })?
                .last_used
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => 0,
        Err(error) => return Err(error),
    };
    let next = last_used.checked_add(1).ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            format!("first-owner controller {what} is exhausted"),
        )
    })?;
    let temporary = path.with_extension("json.tmp");
    let contents = serde_json::to_vec(&Spent { last_used: next })?;
    let mut file = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .open(&temporary)?;
    file.write_all(&contents)?;
    file.sync_all()?;
    drop(file);
    std::fs::rename(&temporary, path)?;
    Ok(next)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_value_is_durable_before_use_and_never_reoffered() {
        let root = tempfile::tempdir().unwrap();
        let mut state = FileControllerState::new(root.path());
        assert_eq!(state.reserve_counter().unwrap(), 1);
        assert_eq!(state.reserve_counter().unwrap(), 2);
        assert_eq!(state.reserve_sequence().unwrap(), 1);
        let mut again = FileControllerState::new(root.path());
        assert_eq!(again.reserve_counter().unwrap(), 3);
        assert_eq!(again.reserve_sequence().unwrap(), 2);
        assert!(!state.counter_path().with_extension("json.tmp").exists());
        std::fs::write(state.sequence_path(), b"not json").unwrap();
        assert!(again.reserve_sequence().is_err());
    }
}
