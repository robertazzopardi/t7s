use core::fmt::{self, Debug, Display, Formatter};

use k9tui::pty::Pty;

use crate::docker::client::DaemonHealth;

/// Top-level application state.
#[derive(Default)]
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
    /// In-app `docker exec` shell in the main content panel.
    Exec { id: String, name: String, pty: Pty },
}

impl Debug for AppState {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        match self {
            Self::Connecting => f.write_str("Connecting"),
            Self::ConnectError(m) => {
                f.debug_tuple("ConnectError").field(m).finish()
            }
            Self::List => f.write_str("List"),
            Self::Logs { id, name } => f
                .debug_struct("Logs")
                .field("id", id)
                .field("name", name)
                .finish(),
            Self::Info(h) => f.debug_tuple("Info").field(h).finish(),
            Self::Processes { id, name } => f
                .debug_struct("Processes")
                .field("id", id)
                .field("name", name)
                .finish(),
            Self::Describe { name, text } => f
                .debug_struct("Describe")
                .field("name", name)
                .field("text", text)
                .finish(),
            Self::Exec { id, name, .. } => f
                .debug_struct("Exec")
                .field("id", id)
                .field("name", name)
                .field("pty", &"<pty>")
                .finish(),
        }
    }
}

impl PartialEq for AppState {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Connecting, Self::Connecting) | (Self::List, Self::List) => {
                true
            }
            (Self::ConnectError(a), Self::ConnectError(b)) => a == b,
            (
                Self::Logs {
                    id: a_id,
                    name: a_name,
                },
                Self::Logs {
                    id: b_id,
                    name: b_name,
                },
            )
            | (
                Self::Processes {
                    id: a_id,
                    name: a_name,
                },
                Self::Processes {
                    id: b_id,
                    name: b_name,
                },
            ) => a_id == b_id && a_name == b_name,
            (Self::Info(a), Self::Info(b)) => a == b,
            (
                Self::Describe {
                    name: a_name,
                    text: a_text,
                },
                Self::Describe {
                    name: b_name,
                    text: b_text,
                },
            ) => a_name == b_name && a_text == b_text,
            (
                Self::Exec {
                    id: a_id,
                    name: a_name,
                    ..
                },
                Self::Exec {
                    id: b_id,
                    name: b_name,
                    ..
                },
            ) => a_id == b_id && a_name == b_name,
            _ => false,
        }
    }
}

impl Eq for AppState {}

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
