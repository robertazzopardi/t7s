use core::fmt::{self, Display, Formatter};

use crate::docker::client::DaemonHealth;

/// Top-level application state.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum AppState {
    /// Still trying to reach the Docker daemon.
    #[default]
    Connecting,
    /// Daemon unreachable — show the error and offer retry.
    ConnectError(String),
    /// Normal resource list view (containers/images/volumes/networks).
    List,
    /// Full-screen log tail for one container.
    Logs { id: String, name: String },
    /// Daemon health/info panel (c8s's single-daemon analog of a fleet health
    /// dashboard) — version, API version, OS/arch, container counts, image count.
    Info(DaemonHealth),
    /// Full-screen process table for one container.
    Processes { id: String, name: String },
    /// Full-screen `docker inspect`-style details for one container.
    Describe { name: String, text: String },
}

/// Which resource-type table the list view is currently showing.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ResourceKind {
    #[default]
    Containers,
    Images,
    Volumes,
    Networks,
}

impl ResourceKind {
    /// Next or previous resource kind, wrapping at the ends.
    #[must_use]
    pub const fn sibling(self, next: bool) -> Self {
        if next {
            match self {
                Self::Containers => Self::Images,
                Self::Images => Self::Volumes,
                Self::Volumes => Self::Networks,
                Self::Networks => Self::Containers,
            }
        } else {
            match self {
                Self::Containers => Self::Networks,
                Self::Images => Self::Containers,
                Self::Volumes => Self::Images,
                Self::Networks => Self::Volumes,
            }
        }
    }
}

impl Display for ResourceKind {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Containers => "Containers",
            Self::Images => "Images",
            Self::Volumes => "Volumes",
            Self::Networks => "Networks",
        })
    }
}
