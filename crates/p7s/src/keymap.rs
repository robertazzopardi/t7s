use k9tui::config::AppSpec;

/// `p7s` definitions live in `config.toml`.
pub const SPEC: AppSpec = AppSpec {
    name: "p7s",
    config: include_str!("config.toml"),
};

#[cfg(test)]
mod tests {
    use k9tui::config::resolve;

    use super::*;

    #[test]
    fn builtin_files_validate() {
        let config = resolve(None, &SPEC, "test").unwrap();
        assert_eq!(config.command_display.as_deref(), Some("name"));
    }

    #[test]
    fn user_can_select_cmdline() {
        let config =
            resolve(Some("[p7s]\ncommand-display = \"cmdline\"\n"), &SPEC, "t")
                .unwrap();
        assert_eq!(config.command_display.as_deref(), Some("cmdline"));
    }
}
