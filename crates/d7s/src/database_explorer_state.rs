use std::sync::Arc;

use k9tui::{
    keymap::{Keymap, Nav},
    widgets::hotkey::{Hotkey, HotkeyDescription},
};
use ratatui::widgets::TableState;

use crate::{
    app_state::DatabaseExplorerState,
    db::{
        Column, Database, DatabaseInfo, Schema, Table, connection::Connection,
    },
    filtered_data::FilteredData,
    services::preferences_service::PreferencesService,
    ui::widgets::{raw_table::RawTableRow, sql_executor::SqlExecutorState},
    virtual_table::VirtualTableMeta,
};

/// Actions that reopen the recent tables, most recent first.
pub const RECENT_ACTIONS: [&str; 5] =
    ["recent-1", "recent-2", "recent-3", "recent-4", "recent-5"];

/// Groups all database exploration state together
#[derive(Default)]
pub struct DatabaseExplorer {
    /// The active database connection
    pub connection: Connection,
    /// The active database client
    pub database: Option<Arc<dyn Database>>,
    /// Current navigation state in the database
    pub state: DatabaseExplorerState,
    /// Connection list with filtering
    pub connections: FilteredData<Connection>,
    /// Previous state before entering SQL executor (to restore on exit)
    pub previous_state: Option<DatabaseExplorerState>,
    /// Cached database list
    pub databases: Option<FilteredData<DatabaseInfo>>,
    /// Cached schema data
    pub schemas: Option<FilteredData<Schema>>,
    /// Cached table data for current schema
    pub tables: Option<FilteredData<Table>>,
    /// Cached column data for current table
    pub columns: Option<FilteredData<Column>>,
    /// Column metadata for the open table data view (insert / editability).
    pub table_columns: Option<Vec<Column>>,
    pub table_pk_names: Option<Vec<String>>,
    /// Cached table row data
    pub table_data: Option<FilteredData<RawTableRow>>,
    /// Paging metadata when browsing table rows (`None` when not viewing table data).
    pub table_data_virtual: Option<VirtualTableMeta>,
    /// SQL executor state
    pub sql_executor: SqlExecutorState,
    /// Most recently opened tables (schema, table), newest first; max 5 entries.
    pub recent_tables: Vec<(String, String)>,
}

impl DatabaseExplorer {
    /// Create a new `DatabaseExplorer` with a connection and database client
    pub fn new(
        connection: Connection,
        database: Option<Arc<dyn Database>>,
    ) -> Self {
        Self {
            connection,
            database,
            connections: FilteredData::default(),
            state: DatabaseExplorerState::Databases,
            previous_state: None,
            databases: None,
            schemas: None,
            tables: None,
            columns: None,
            table_columns: None,
            table_pk_names: None,
            table_data: None,
            table_data_virtual: None,
            sql_executor: SqlExecutorState::new(),
            recent_tables: Vec::new(),
        }
    }

    /// Record that a table was opened for data view; updates MRU (max 5).
    pub fn record_recent_table_open(&mut self, schema: &str, table: &str) {
        let pair = (schema.to_string(), table.to_string());
        self.recent_tables.retain(|p| p != &pair);
        self.recent_tables.insert(0, pair);
        self.recent_tables.truncate(5);
        let _ = PreferencesService::save_recent_tables(&self.recent_tables);
    }

    /// Pick the next/prev recent table for `[`/`]`, keeping cycle order stable.
    ///
    /// When already viewing a recent table, rotates the MRU so repeated sibling
    /// keys walk the ring instead of bouncing between the top two. When not on
    /// a recent table, returns the first (`next`) or last (`prev`) entry.
    #[must_use]
    pub fn take_recent_sibling(
        &mut self,
        next: bool,
    ) -> Option<(String, String)> {
        if self.recent_tables.is_empty() {
            return None;
        }
        let on_recent = match &self.state {
            DatabaseExplorerState::TableData(schema, table) => self
                .recent_tables
                .iter()
                .position(|(s, t)| s == schema && t == table),
            DatabaseExplorerState::Connections
            | DatabaseExplorerState::Databases
            | DatabaseExplorerState::Schemas
            | DatabaseExplorerState::Tables(_)
            | DatabaseExplorerState::Columns(..)
            | DatabaseExplorerState::SqlResults(_) => None,
        };
        match on_recent {
            None => {
                let i = if next {
                    0
                } else {
                    self.recent_tables.len() - 1
                };
                self.recent_tables.get(i).cloned()
            }
            Some(i) => {
                self.recent_tables.rotate_left(i);
                if self.recent_tables.len() > 1 {
                    if next {
                        let first = self.recent_tables.remove(0);
                        self.recent_tables.push(first);
                    } else if let Some(last) = self.recent_tables.pop() {
                        self.recent_tables.insert(0, last);
                    }
                    let _ = PreferencesService::save_recent_tables(
                        &self.recent_tables,
                    );
                }
                self.recent_tables.first().cloned()
            }
        }
    }

    /// Hotkey strip for the MRU column (`1`–`5` → reopen table data).
    #[must_use]
    pub fn recent_table_hotkeys(&self, keymap: &Keymap) -> Vec<Hotkey> {
        self.recent_tables
            .iter()
            .zip(RECENT_ACTIONS)
            .map(|((schema, table), action)| Hotkey {
                keycode: keymap.get(action),
                description: HotkeyDescription::RecentTable {
                    schema: schema.clone(),
                    table: table.clone(),
                },
                key_display: None,
                action: None,
            })
            .collect()
    }

    /// Navigate the currently active explorer table (excludes Connections and `SqlExecutor`)
    pub fn navigate_current(&mut self, nav: Nav) {
        match &self.state {
            DatabaseExplorerState::Databases => {
                if let Some(ref mut t) = self.databases {
                    t.navigate(nav);
                }
            }
            DatabaseExplorerState::Schemas => {
                if let Some(ref mut t) = self.schemas {
                    t.navigate(nav);
                }
            }
            DatabaseExplorerState::Tables(_) => {
                if let Some(ref mut t) = self.tables {
                    t.navigate(nav);
                }
            }
            DatabaseExplorerState::Columns(_, _) => {
                if let Some(ref mut t) = self.columns {
                    t.navigate(nav);
                }
            }
            DatabaseExplorerState::TableData(_, _) => {
                if let Some(ref mut t) = self.table_data {
                    t.navigate(nav);
                }
            }
            DatabaseExplorerState::Connections
            | DatabaseExplorerState::SqlResults(_) => {}
        }
    }

    pub fn current_table_state_mut(&mut self) -> Option<&mut TableState> {
        let state = &mut self.state;
        match state {
            DatabaseExplorerState::Connections => {
                Some(&mut self.connections.table.view.state)
            }
            DatabaseExplorerState::Databases => {
                self.databases.as_mut().map(|dbs| &mut dbs.table.view.state)
            }
            DatabaseExplorerState::Schemas => self
                .schemas
                .as_mut()
                .map(|schemas| &mut schemas.table.view.state),
            DatabaseExplorerState::Tables(_) => self
                .tables
                .as_mut()
                .map(|tables| &mut tables.table.view.state),
            DatabaseExplorerState::Columns(_, _) => self
                .columns
                .as_mut()
                .map(|columns| &mut columns.table.view.state),
            DatabaseExplorerState::TableData(_, _) => self
                .table_data
                .as_mut()
                .map(|table_data| &mut table_data.table.view.state),
            DatabaseExplorerState::SqlResults(_) => {
                Some(&mut self.sql_executor.table_state.view.state)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn explorer_with_recent(
        tables: &[(&str, &str)],
        current: Option<(&str, &str)>,
    ) -> DatabaseExplorer {
        let recent_tables = tables
            .iter()
            .map(|(s, t)| ((*s).to_string(), (*t).to_string()))
            .collect();
        let mut explorer = DatabaseExplorer {
            recent_tables,
            ..DatabaseExplorer::default()
        };
        if let Some((s, t)) = current {
            explorer.state =
                DatabaseExplorerState::TableData(s.into(), t.into());
        }
        explorer
    }

    #[test]
    fn take_recent_sibling_cycles_without_scrambling() {
        let mut explorer = explorer_with_recent(
            &[("s", "a"), ("s", "b"), ("s", "c")],
            Some(("s", "a")),
        );
        assert_eq!(
            explorer.take_recent_sibling(true),
            Some(("s".into(), "b".into()))
        );
        assert_eq!(
            explorer.recent_tables,
            vec![
                ("s".into(), "b".into()),
                ("s".into(), "c".into()),
                ("s".into(), "a".into()),
            ]
        );
        explorer.state =
            DatabaseExplorerState::TableData("s".into(), "b".into());
        assert_eq!(
            explorer.take_recent_sibling(true),
            Some(("s".into(), "c".into()))
        );
        explorer.state =
            DatabaseExplorerState::TableData("s".into(), "c".into());
        assert_eq!(
            explorer.take_recent_sibling(false),
            Some(("s".into(), "b".into()))
        );
    }

    #[test]
    fn take_recent_sibling_opens_ends_when_not_on_table() {
        let mut explorer =
            explorer_with_recent(&[("s", "a"), ("s", "b")], None);
        assert_eq!(
            explorer.take_recent_sibling(true),
            Some(("s".into(), "a".into()))
        );
        assert_eq!(
            explorer.take_recent_sibling(false),
            Some(("s".into(), "b".into()))
        );
    }
}
