use std::collections::HashSet;

use xtask::{ReleasePlzParseError, RxWorkspaceError, lint_release_plz_config, parse_release_plz};

#[test]
fn should_parse_multiline_strings_with_utf8_quotes_comments_and_arrays() {
	let utf8_2 = "\u{00E9}";
	let utf8_3 = "\u{2014}";
	let utf8_sparkle = "\u{2728}";
	let utf8_4 = "\u{1F680}";
	assert_eq!(utf8_2.len(), 2);
	assert_eq!(utf8_3.len(), 3);
	assert_eq!(utf8_sparkle.len(), 3);
	assert_eq!(utf8_4.len(), 4);

	let config = format!(
		concat!(
			"[changelog]\n",
			"body = \"\"\"\n",
			"caf{utf8_2} {utf8_3} {utf8_sparkle} {utf8_4}\n",
			"[[package]]\n",
			"name = \"fake_inside_multiline\"\n",
			"\"\"\"\"\n",
			"inline_basic = \"\"\"say \" # hi\"\"\"\n",
			"inline_literal = '''don't # hi'''\n",
			"\n",
			"[[package]]\n",
			"name = \"\"\"\n",
			"rx_core\"\"\"\n",
			"git_tag_name = \"core-v{{{{ version }}}}\" # inline comment\n",
			"version_group = '''rx_core'''\n",
			"changelog_include = [\n",
			"  \"rx_core_common\",\n",
			"]\n",
			"\n",
			"[other]\n",
			"name = \"ignored_other_section\"\n",
		),
		utf8_2 = utf8_2,
		utf8_3 = utf8_3,
		utf8_sparkle = utf8_sparkle,
		utf8_4 = utf8_4,
	);

	let parsed = parse_release_plz(&config).expect("valid TOML must parse");
	assert_eq!(parsed.len(), 1);
	assert_eq!(parsed[0].name, "rx_core");
	assert_eq!(parsed[0].version_group.as_deref(), Some("rx_core"));
	assert_eq!(
		parsed[0].git_tag_name.as_deref(),
		Some("core-v{{ version }}")
	);

	let workspace_crates = HashSet::from(["rx_core".to_string()]);
	lint_release_plz_config(&workspace_crates, &config).expect("valid config must pass lint");
}

#[test]
fn should_reject_invalid_toml_syntax_and_non_string_fields() {
	let bad_syntax = "[[package]\nname = \"rx_core\"\n";
	let err = parse_release_plz(bad_syntax).expect_err("invalid TOML syntax must fail");
	assert!(matches!(err, ReleasePlzParseError::ParseConfig(_)));
	let rendered = err.to_string();
	assert!(rendered.starts_with("failed to parse release-plz.toml: "));
	assert!(rendered.len() > "failed to parse release-plz.toml: ".len());

	let not_array = "[package]\nname = \"rx_core\"\n";
	let err = parse_release_plz(not_array).expect_err("non-array package section must fail");
	assert!(matches!(err, ReleasePlzParseError::PackagesNotAnArray));

	let entry_not_table = "package = [\"rx_core\"]\n";
	let err = parse_release_plz(entry_not_table).expect_err("non-table package entry must fail");
	assert!(matches!(
		err,
		ReleasePlzParseError::PackageEntryNotTable { index: 0 }
	));

	let missing_name = "[[package]]\nversion_group = \"rx_core\"\n";
	let err = parse_release_plz(missing_name).expect_err("missing name must fail");
	assert!(matches!(
		err,
		ReleasePlzParseError::MissingPackageName { index: 0 }
	));

	let empty_name = "[[package]]\nname = \"\"\n";
	let err = parse_release_plz(empty_name).expect_err("empty name must fail");
	assert!(matches!(
		err,
		ReleasePlzParseError::EmptyPackageName { index: 0 }
	));

	let non_string_name = "[[package]]\nname = 42\n";
	let err = parse_release_plz(non_string_name).expect_err("non-string name must fail");
	assert!(matches!(
		err,
		ReleasePlzParseError::InvalidFieldType {
			index: 0,
			field: "name"
		}
	));

	let non_string_group = "[[package]]\nname = \"rx_core\"\nversion_group = true\n";
	let err = parse_release_plz(non_string_group).expect_err("non-string version_group must fail");
	assert!(matches!(
		err,
		ReleasePlzParseError::InvalidFieldType {
			index: 0,
			field: "version_group"
		}
	));

	let non_string_tag = "[[package]]\nname = \"rx_core\"\ngit_tag_name = [\"v1\"]\n";
	let err = parse_release_plz(non_string_tag).expect_err("non-string git_tag_name must fail");
	assert!(matches!(
		err,
		ReleasePlzParseError::InvalidFieldType {
			index: 0,
			field: "git_tag_name"
		}
	));
}

#[test]
fn should_report_orphan_duplicate_and_simultaneous_wrong_fields() {
	let workspace_crates = HashSet::from(["rx_core".to_string(), "rx_bevy".to_string()]);
	let config = r#"
[[package]]
name = "rx_core"
git_tag_name = "core-v{{ version }}"
version_group = "rx_core"

[[package]]
name = "rx_core"
git_tag_name = "core-v{{ version }}"
version_group = "rx_core"

[[package]]
name = "rx_bevy"
git_tag_name = "wrong-tag"
version_group = "wrong_group"

[[package]]
name = "rx_core_deleted_crate"
git_tag_name = "core-v{{ version }}"
version_group = "rx_core"
"#;

	let err = lint_release_plz_config(&workspace_crates, config)
		.expect_err("duplicate, misconfigured and orphan entries must fail");
	let RxWorkspaceError::WorkspaceProblems(problems) = err else {
		panic!("expected WorkspaceProblems, got {err:?}");
	};

	let core_problems = problems
		.problems_for_package("rx_core")
		.expect("duplicate rx_core must be reported");
	assert_eq!(core_problems.len(), 1);
	assert!(core_problems[0].to_string().contains("Duplicate entry"));

	let bevy_problems = problems
		.problems_for_package("rx_bevy")
		.expect("both wrong version_group and wrong git_tag_name must be reported");
	assert_eq!(bevy_problems.len(), 2);
	let bevy_text: String = bevy_problems
		.iter()
		.map(ToString::to_string)
		.collect::<Vec<_>>()
		.join("\n");
	assert!(bevy_text.contains("Wrong version_group"));
	assert!(bevy_text.contains("Wrong git_tag_name"));

	let orphan_problems = problems
		.problems_for_package("rx_core_deleted_crate")
		.expect("orphan entry must be reported");
	assert_eq!(orphan_problems.len(), 1);
	assert!(orphan_problems[0].to_string().contains("Orphan entry"));
}

#[test]
fn should_report_missing_entries_for_omitted_workspace_crates() {
	let workspace_crates = HashSet::from(["rx_core".to_string(), "rx_bevy".to_string()]);

	let err = lint_release_plz_config(&workspace_crates, "")
		.expect_err("empty config must fail for missing workspace crates");
	let RxWorkspaceError::WorkspaceProblems(problems) = err else {
		panic!("expected WorkspaceProblems, got {err:?}");
	};
	let core_missing = problems
		.problems_for_package("rx_core")
		.expect("rx_core missing entry must be reported");
	assert_eq!(core_missing.len(), 1);
	assert!(core_missing[0].to_string().contains("Entry missing"));
	assert!(core_missing[0].to_string().contains("name = \"rx_core\""));

	let partial_config = r#"
[[package]]
name = "rx_core"
git_tag_name = "core-v{{ version }}"
version_group = "rx_core"
"#;
	let err = lint_release_plz_config(&workspace_crates, partial_config)
		.expect_err("omitted workspace crate must fail");
	let RxWorkspaceError::WorkspaceProblems(problems) = err else {
		panic!("expected WorkspaceProblems, got {err:?}");
	};
	assert!(problems.problems_for_package("rx_core").is_none());
	let bevy_missing = problems
		.problems_for_package("rx_bevy")
		.expect("omitted rx_bevy must be reported");
	assert_eq!(bevy_missing.len(), 1);
	assert!(bevy_missing[0].to_string().contains("Entry missing"));
	assert!(bevy_missing[0].to_string().contains("name = \"rx_bevy\""));
}
