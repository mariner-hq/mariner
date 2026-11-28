//! Theme packages: declarative token and layout manifests.
//!
//! A theme is one declarative manifest: CSS token values plus a closed set of
//! layout roles. Built-ins are embedded from `themes/*.json`, so the binary
//! has no runtime file dependency; uploaded packages will use the same
//! registry when persistence lands.

mod error;
mod registry;
mod service;
mod validate;

pub use error::ThemeError;
pub use mariner_types::theme::*;
pub use mariner_types::theme_contract::{contract, default_theme_id};
pub use registry::ThemeRegistry;
pub use service::ThemeService;
pub use validate::parse_manifest;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Profile, ProfileKind};

    fn registry_with(themes: Vec<ThemeManifest>) -> ThemeRegistry {
        ThemeRegistry::from_manifests(themes, default_theme_id())
    }

    fn manifest(id: &str, extends: Option<&str>, tokens: &[(&str, &str)]) -> ThemeManifest {
        ThemeManifest {
            schema: contract().schema,
            id: id.to_owned(),
            name: id.to_owned(),
            description: None,
            extends: extends.map(str::to_owned),
            tokens: tokens
                .iter()
                .map(|(key, value)| ((*key).to_owned(), (*value).to_owned()))
                .collect(),
            layout: None,
            capabilities: None,
            css: None,
        }
    }

    #[test]
    fn builtin_manifest_parses_and_is_complete() {
        let registry = ThemeRegistry::try_builtin().expect("built-in themes must parse");
        assert!(registry.list().len() >= 10);
        let theme = registry.default_theme().expect("default theme exists");
        assert_eq!(theme.id, default_theme_id());
        assert_eq!(theme.schema, contract().schema);
        assert!(theme.tokens.len() > 100, "every token must be declared");
        assert!(theme.layout.is_some());
    }

    #[test]
    fn persona_packs_override_layout_and_capabilities() {
        let registry = ThemeRegistry::try_builtin().expect("built-in themes must parse");

        let kid = registry.resolve(Some("kid")).expect("kid resolves");
        assert_eq!(kid.layout.nav, NavRole::Bottom);
        assert_eq!(kid.layout.nav_set, NavSet::Kid);
        assert_eq!(kid.layout.targets, TargetSize::Large);
        assert_eq!(kid.layout.focus, FocusMode::Bold);
        assert!(!kid.capabilities.show_rating_text);

        let grandparent = registry
            .resolve(Some("grandparent"))
            .expect("grandparent resolves");
        assert_eq!(grandparent.layout.nav, NavRole::Rail);
        assert_eq!(grandparent.layout.nav_set, NavSet::Simple);
        assert_eq!(grandparent.layout.targets, TargetSize::Large);
        assert_eq!(grandparent.layout.hero, HeroMode::None);
        assert_eq!(grandparent.layout.type_scale, TypeScale::Large);
        assert_eq!(grandparent.layout.motion, MotionMode::Reduced);
        assert!(grandparent.capabilities.show_rating_text);

        let light = registry
            .resolve(Some("mariner-light"))
            .expect("mariner-light resolves");
        assert_eq!(
            light.tokens.get("color-scheme").map(String::as_str),
            Some("light")
        );
    }

    #[test]
    fn resolve_defaults_to_the_default_package() {
        let registry = ThemeRegistry::try_builtin().expect("built-in theme must parse");
        let resolved = registry.resolve(None).expect("default resolves");
        assert_eq!(resolved.id, default_theme_id());
        assert_eq!(resolved.layout.nav, NavRole::Rail);
        assert!(resolved.capabilities.show_rating_text);
        assert_eq!(
            resolved
                .tokens
                .get("surface-container-high")
                .map(String::as_str),
            Some("#2a2a2b")
        );
    }

    #[test]
    fn resolve_merges_parent_tokens_and_child_layout() {
        let mut parent = manifest("parent", None, &[("accent", "#000"), ("bg", "#111")]);
        parent.layout = Some(ThemeLayoutPatch {
            density: Some(Density::Compact),
            type_scale: Some(TypeScale::Large),
            ..ThemeLayoutPatch::default()
        });
        let mut child = manifest("child", Some("parent"), &[("accent", "#fff")]);
        child.layout = Some(ThemeLayoutPatch {
            nav: Some(NavRole::Tiles),
            ..ThemeLayoutPatch::default()
        });
        let registry = registry_with(vec![parent, child]);

        let resolved = registry.resolve(Some("child")).expect("resolves");
        assert_eq!(
            resolved.tokens.get("accent").map(String::as_str),
            Some("#fff")
        );
        assert_eq!(resolved.tokens.get("bg").map(String::as_str), Some("#111"));
        assert_eq!(resolved.layout.nav, NavRole::Tiles);
        // Omitted roles inherit the parent's non-default values.
        assert_eq!(resolved.layout.density, Density::Compact);
        assert_eq!(resolved.layout.type_scale, TypeScale::Large);
    }

    #[test]
    fn resolve_rejects_a_cycle() {
        let registry = registry_with(vec![
            manifest("a", Some("b"), &[]),
            manifest("b", Some("a"), &[]),
        ]);
        assert_eq!(
            registry.resolve(Some("a")),
            Err(ThemeError::Cycle("a".to_owned()))
        );
    }

    #[test]
    fn resolve_rejects_unknown_parent() {
        let registry = registry_with(vec![manifest("a", Some("missing"), &[])]);
        assert_eq!(
            registry.resolve(Some("a")),
            Err(ThemeError::UnknownParent {
                child: "a".to_owned(),
                parent: "missing".to_owned(),
            })
        );
    }

    #[test]
    fn catalog_lists_the_builtins() {
        let registry = ThemeRegistry::try_builtin().expect("built-in themes must parse");
        let themes = registry.list();
        assert!(themes.len() >= 10);
        assert_eq!(themes[0].id, default_theme_id());
        assert!(themes.iter().any(|theme| theme.id == "kid"));
        assert!(themes.iter().any(|theme| theme.id == "grandparent"));
        assert!(themes.iter().any(|theme| theme.id == "mariner-light"));
        assert!(themes.iter().any(|theme| theme.id == "vaporwave"));
    }

    #[test]
    fn rejects_layout_owned_tokens() {
        let raw = r#"{"schema":1,"id":"x","name":"X","tokens":{"spacing":"0.3rem"}}"#;
        assert!(matches!(parse_manifest(raw), Err(ThemeError::Invalid(_))));

        let raw = r#"{"schema":1,"id":"x","name":"X","tokens":{"shell-main-top":"9rem"}}"#;
        assert!(matches!(parse_manifest(raw), Err(ThemeError::Invalid(_))));
    }

    #[test]
    fn rejects_oversized_manifests_ids_and_token_keys() {
        let huge = format!(
            r#"{{"schema":1,"id":"x","name":"X","description":"{}"}}"#,
            "a".repeat(contract().limits.manifest_bytes)
        );
        assert!(matches!(parse_manifest(&huge), Err(ThemeError::Invalid(_))));

        let long_id = format!(
            r#"{{"schema":1,"id":"{}","name":"X"}}"#,
            "a".repeat(contract().limits.id_bytes + 1)
        );
        assert!(matches!(
            parse_manifest(&long_id),
            Err(ThemeError::Invalid(_))
        ));

        let long_key = format!(
            r##"{{"schema":1,"id":"x","name":"X","tokens":{{"{}":"#000"}}}}"##,
            "a".repeat(contract().limits.token_key_bytes + 1)
        );
        assert!(matches!(
            parse_manifest(&long_key),
            Err(ThemeError::Invalid(_))
        ));
    }

    #[test]
    fn sanitizes_power_css_and_scopes_selectors() {
        let raw = r##"{"schema":1,"id":"x","name":"X","css":"body { color: #fff; background: #000 } a:hover, :root { --theme-accent-sea-glass: #0ff }"}"##;
        let manifest = parse_manifest(raw).expect("css sanitizes");
        let css = manifest.css.expect("sanitized css");
        assert!(css.contains("html[data-theme=\"x\"] body{color:#fff;background:#000;}"));
        assert!(css.contains("html[data-theme=\"x\"] a:hover,html[data-theme=\"x\"]{"));
        let reparsed = parse_manifest(
            &serde_json::json!({
                "schema": 1,
                "id": "x",
                "name": "X",
                "css": css,
            })
            .to_string(),
        )
        .expect("sanitized css reparses");
        assert_eq!(reparsed.css.as_deref(), Some(css.as_str()));
    }

    #[test]
    fn rejects_unsafe_power_css() {
        for css in [
            "@import 'x.css';",
            "body { background-image: url(x) }",
            "body { color: expression(alert(1)) }",
            "body { content: 'x' }",
            "body { position: fixed }",
        ] {
            let raw = serde_json::json!({
                "schema": 1,
                "id": "x",
                "name": "X",
                "css": css,
            })
            .to_string();
            assert!(
                matches!(parse_manifest(&raw), Err(ThemeError::Invalid(_))),
                "expected css to be rejected: {css}"
            );
        }
    }

    #[test]
    fn rejects_external_image_references() {
        for value in [
            "image-set(\"//host/x.png\" 1x)",
            "-webkit-image-set(\"https://x\" 1x)",
        ] {
            let raw =
                format!(r#"{{"schema":1,"id":"x","name":"X","tokens":{{"logo":"{value}"}}}}"#);
            assert!(
                matches!(parse_manifest(&raw), Err(ThemeError::Invalid(_))),
                "expected {value} to be rejected"
            );
        }
    }

    #[test]
    fn rejects_a_resolved_theme_past_the_token_ceiling() {
        let mut parent = manifest("parent", None, &[]);
        parent.tokens = (0..contract().limits.token_count)
            .map(|index| (format!("p{index}"), "#000".to_owned()))
            .collect();
        let mut child = manifest("child", Some("parent"), &[]);
        child.tokens = (0..contract().limits.token_count)
            .map(|index| (format!("c{index}"), "#fff".to_owned()))
            .collect();
        let registry = registry_with(vec![parent, child]);
        assert!(matches!(
            registry.resolve(Some("child")),
            Err(ThemeError::Invalid(_))
        ));
    }

    #[test]
    fn rejects_an_extends_chain_past_the_depth_ceiling() {
        let mut themes = Vec::new();
        for index in 0..=contract().limits.extends_depth {
            let parent = if index == 0 {
                None
            } else {
                Some(format!("t{}", index - 1))
            };
            themes.push(manifest(&format!("t{index}"), parent.as_deref(), &[]));
        }
        let registry = registry_with(themes);
        assert!(matches!(
            registry.resolve(Some(&format!("t{}", contract().limits.extends_depth))),
            Err(ThemeError::Invalid(_))
        ));
    }

    #[test]
    fn duplicate_ids_keep_the_first_declaration() {
        let registry = ThemeRegistry::from_manifests(
            vec![
                manifest("dup", None, &[("accent", "#000")]),
                manifest("dup", None, &[("accent", "#fff")]),
            ],
            default_theme_id(),
        );
        assert_eq!(registry.list().len(), 1);
        assert_eq!(
            registry
                .resolve(Some("dup"))
                .expect("resolves")
                .tokens
                .get("accent")
                .map(String::as_str),
            Some("#000")
        );
    }

    #[tokio::test]
    async fn user_theme_wins_then_persona_then_default() {
        let db = crate::test_support::test_db().await;
        let service = ThemeService::new(db.pool.clone(), ThemeRegistry::builtin());

        let user = profile_with(Some("mariner-light"), ProfileKind::Standard);
        let resolved = service
            .active_theme_for_profile(Some(&user))
            .await
            .expect("user theme resolves");
        assert_eq!(resolved.id, "mariner-light");

        let missing = profile_with(Some("deleted-theme"), ProfileKind::Standard);
        let resolved = service
            .active_theme_for_profile(Some(&missing))
            .await
            .expect("stale user theme falls back");
        assert_eq!(resolved.id, default_theme_id());

        let kid = profile_with(Some("mariner-light"), ProfileKind::Kid);
        let resolved = service
            .active_theme_for_profile(Some(&kid))
            .await
            .expect("kid user theme resolves");
        assert_eq!(resolved.id, "mariner-light");
        assert!(
            !resolved.capabilities.show_rating_text,
            "kid policy must survive a theme override"
        );

        let kid_default = profile_with(None, ProfileKind::Kid);
        let resolved = service
            .active_theme_for_profile(Some(&kid_default))
            .await
            .expect("kid default resolves");
        assert_eq!(resolved.id, "kid");
    }

    fn profile_with(theme_id: Option<&str>, kind: ProfileKind) -> Profile {
        Profile {
            id: crate::ProfileId::new(),
            user_id: crate::UserId::new(),
            display_name: "Test".to_owned(),
            kind,
            avatar_key: None,
            theme_id: theme_id.map(str::to_owned),
            max_content_rating: None,
            created_at: 0,
            updated_at: 0,
        }
    }

    #[tokio::test]
    async fn imports_activates_and_deletes_an_uploaded_theme() {
        let db = crate::test_support::test_db().await;
        let service = ThemeService::new(db.pool.clone(), ThemeRegistry::builtin())
            .with_write_actor(db.handle.clone());

        let manifest = r##"{
            "schema": 1,
            "id": "custom",
            "name": "Custom",
            "tokens": {"surface": "#000"},
            "layout": {
                "nav": "top",
                "density": "compact",
                "content": "boxed",
                "hero": "none",
                "cards": "landscape",
                "motion": "reduced",
                "chrome": "flat",
                "focus": "bold",
                "typeScale": "large"
            }
        }"##;
        let imported = service.import(manifest).await.expect("import");
        assert_eq!(imported.source, ThemeSource::Upload);
        assert!(!imported.active);

        let list = service.list().await.expect("list");
        assert!(list
            .iter()
            .any(|theme| theme.id == "custom" && theme.source == ThemeSource::Upload));

        service.activate("custom").await.expect("activate");
        let active = service.active_theme().await.expect("active");
        assert_eq!(active.id, "custom");
        assert_eq!(active.layout.nav, NavRole::Top);

        assert_eq!(
            service.delete("custom").await,
            Err(ThemeError::Active("custom".to_owned()))
        );
        service
            .activate(default_theme_id())
            .await
            .expect("re-activate default");
        service.delete("custom").await.expect("delete");
        assert!(service
            .list()
            .await
            .expect("list")
            .iter()
            .all(|theme| theme.id != "custom"));
    }

    #[tokio::test]
    async fn delete_refuses_a_parent_that_is_extended() {
        let db = crate::test_support::test_db().await;
        let service = ThemeService::new(db.pool.clone(), ThemeRegistry::builtin())
            .with_write_actor(db.handle.clone());

        let base = r##"{"schema":1,"id":"base","name":"Base","tokens":{"surface":"#111"}}"##;
        let child = r##"{"schema":1,"id":"child","name":"Child","extends":"base","tokens":{"accent":"#222"}}"##;
        service.import(base).await.expect("import base");
        service.import(child).await.expect("import child");

        assert_eq!(
            service.delete("base").await,
            Err(ThemeError::InUse("base".to_owned()))
        );
        service.delete("child").await.expect("delete child");
        service.delete("base").await.expect("delete base");
    }

    #[tokio::test]
    async fn rejects_builtin_ids_and_invalid_manifests() {
        let db = crate::test_support::test_db().await;
        let service = ThemeService::new(db.pool.clone(), ThemeRegistry::builtin())
            .with_write_actor(db.handle.clone());

        let builtin = r#"{"schema":1,"id":"mariner-dark","name":"Nope"}"#;
        assert!(matches!(
            service.import(builtin).await,
            Err(ThemeError::Builtin(_))
        ));

        let invalid = r#"{"schema":1,"id":"bad","name":"Bad","tokens":{"background":"url(evil)"}}"#;
        assert!(matches!(
            service.import(invalid).await,
            Err(ThemeError::Invalid(_))
        ));
    }
}
