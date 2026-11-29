use std::{
	collections::{HashMap, HashSet},
	fs,
	path::PathBuf,
	sync::atomic::{AtomicUsize, Ordering},
};

use cargo_metadata::{PackageId, PackageName, camino::Utf8PathBuf};
use xtask::{
	CodecovLintParseError, RuleIgnores, RxAggregatorLintProblem, RxCrateCategory, RxPackage,
	RxWorkspace, RxWorkspaceError, TransitiveFeature, WorkspaceProblems, collect_rx_packages,
	lint_codecov_config, lint_docs_in, lint_readme_content, lint_rx_package,
	lint_rx_package_has_lib_rs_entries,
};

struct TempWorkspaceDir {
	path: PathBuf,
}

impl TempWorkspaceDir {
	fn new(label: &str) -> Self {
		static COUNTER: AtomicUsize = AtomicUsize::new(0);
		let unique = COUNTER.fetch_add(1, Ordering::Relaxed);
		let path = std::env::temp_dir().join(format!(
			"rx_bevy_xtask_test_{label}_{}_{unique}",
			std::process::id()
		));
		let _ = fs::remove_dir_all(&path);
		fs::create_dir_all(&path).expect("create temp dir");
		Self { path }
	}

	fn utf8_path(&self) -> Utf8PathBuf {
		Utf8PathBuf::from_path_buf(self.path.clone()).expect("utf8 temp dir")
	}
}

impl Drop for TempWorkspaceDir {
	fn drop(&mut self) {
		let _ = fs::remove_dir_all(&self.path);
	}
}

#[test]
fn should_report_malformed_rx_crate_names_as_lint_failures() {
	let workspace = RxWorkspace::parse_workspace().expect("workspace parses");
	let sample = workspace
		.rx_packages
		.get("rx_core_operator_map")
		.expect("map package exists")
		.package
		.clone();

	let mut malformed_category = sample.clone();
	malformed_category.id = PackageId {
		repr: "synthetic-invalid-category".to_string(),
	};
	malformed_category.name = PackageName::new("rx_core_unknown_foo".to_string());

	let mut missing_third_segment = sample.clone();
	missing_third_segment.id = PackageId {
		repr: "synthetic-missing-segment".to_string(),
	};
	missing_third_segment.name = PackageName::new("rx_core_operator".to_string());

	let mut invalid_aggregator = sample;
	invalid_aggregator.id = PackageId {
		repr: "synthetic-invalid-aggregator".to_string(),
	};
	invalid_aggregator.name = PackageName::new("rx_other_operator_foo".to_string());

	let mut packages = HashMap::new();
	packages.insert(malformed_category.id.clone(), malformed_category);
	packages.insert(missing_third_segment.id.clone(), missing_third_segment);
	packages.insert(invalid_aggregator.id.clone(), invalid_aggregator);

	let err = collect_rx_packages(&packages, &workspace.aggregator_packages)
		.expect_err("malformed workspace crates must fail");

	let RxWorkspaceError::WorkspaceProblems(problems) = err else {
		panic!("expected WorkspaceProblems, got {err:?}");
	};
	assert!(
		problems
			.problems_for_package("rx_core_unknown_foo")
			.is_some()
	);
	assert!(problems.problems_for_package("rx_core_operator").is_some());
	let invalid_aggregator_problems = problems
		.problems_for_package("rx_other_operator_foo")
		.expect("unknown rx_* aggregator must fail");
	assert!(
		invalid_aggregator_problems[0]
			.to_string()
			.contains("Not a valid aggregator crate: rx_other")
	);
}

#[test]
fn should_continue_after_optional_transitive_feature_and_report_all_missing_exports() {
	let workspace = RxWorkspace::parse_workspace().expect("workspace parses");
	let mut rx_package = workspace
		.rx_packages
		.get("rx_core_operator_map")
		.expect("map package exists")
		.clone();

	rx_package.package.features.remove("compose");
	rx_package.aggregator.lib_rs.clear();

	let custom_features = vec![
		TransitiveFeature {
			name: "compose".to_string(),
			export_module: "extension_compose".to_string(),
			optional: true,
		},
		TransitiveFeature {
			name: "pipe".to_string(),
			export_module: "extension_pipe".to_string(),
			optional: false,
		},
		TransitiveFeature {
			name: "extra".to_string(),
			export_module: "extension_extra".to_string(),
			optional: false,
		},
	];

	let mut problems = WorkspaceProblems::default();
	let mut scope = problems.scope(rx_package.package.name.as_str());
	lint_rx_package_has_lib_rs_entries(&rx_package, &[], &custom_features, &mut scope);

	let reported = problems
		.problems_for_package("rx_core_operator_map")
		.expect("expected missing export problems");
	assert_eq!(reported.len(), 3);
	let rendered = problems.to_string();
	assert!(rendered.contains("::operator::*"));
	assert!(rendered.contains("::extension_pipe::*"));
	assert!(rendered.contains("::extension_extra::*"));
	assert!(!rendered.contains("::extension_compose::*"));
}

#[test]
fn should_validate_observable_fn_transitive_feature_and_format_error_message() {
	let workspace = RxWorkspace::parse_workspace().expect("workspace parses");
	let mut rx_package = workspace
		.rx_packages
		.get("rx_core_observable_just")
		.expect("just package exists")
		.clone();

	rx_package
		.aggregator
		.package
		.features
		.get_mut("observable_fn")
		.expect("observable_fn feature group exists")
		.retain(|entry| entry != "rx_core_observable_just?/observable_fn");
	rx_package.aggregator.lib_rs = rx_package
		.aggregator
		.lib_rs
		.replace("pub use rx_core_observable_just::observable_fn::*;", "");

	let mut problems = WorkspaceProblems::default();
	let mut scope = problems.scope(rx_package.package.name.as_str());
	lint_rx_package(
		&rx_package,
		&RuleIgnores::default(),
		&workspace.aggregator_packages,
		&mut scope,
	);

	let rendered = problems.to_string();
	assert!(rendered.contains("rx_core_observable_just?/observable_fn"));
	assert!(rendered.contains("missing from its group"));
	assert!(!rendered.contains("from from"));
	assert!(rendered.contains("rx_core_observable_just::observable_fn::*"));

	let err = RxAggregatorLintProblem::TransitiveFeatureMissingFromGroup(
		"feat".to_string(),
		"group".to_string(),
		"rx_core".to_string(),
	);
	assert!(!err.to_string().contains("from from"));
}

#[test]
fn should_detect_missing_observer_docs_and_broken_includes() {
	let workspace = RxWorkspace::parse_workspace().expect("workspace parses");
	let observer_fn = workspace
		.rx_packages
		.get("rx_core_observer_fn")
		.expect("observer_fn exists")
		.clone();

	assert_eq!(
		RxCrateCategory::Observer
			.doc_directory("rx_core".to_string())
			.map(|p| p.as_str()),
		Some("observer")
	);

	let mut missing_observer_pkg = observer_fn.package.clone();
	missing_observer_pkg.name = PackageName::new("rx_core_observer_custom".to_string());
	let missing_observer = RxPackage::parse(missing_observer_pkg, &workspace.aggregator_packages)
		.expect("custom observer parses");

	let temp = TempWorkspaceDir::new("docs");
	let root = temp.utf8_path();
	fs::create_dir_all(root.join("docs/observer")).expect("create observer dir");
	fs::create_dir_all(root.join("crates/rx_core_observer_fn")).expect("create crate dir");
	fs::write(
		root.join("crates/rx_core_observer_fn/readme.md"),
		"# observer_fn\n",
	)
	.expect("write crate readme");
	fs::write(
		root.join("docs/SUMMARY.md"),
		"# Summary\n- [fn](observer/fn.md)\n",
	)
	.expect("write summary");
	fs::write(
		root.join("docs/observer/fn.md"),
		concat!(
			"{{#include ../../crates/rx_core_observer_fn/readme.md}}\n",
			"{{#include ../../crates/rx_core_observer_fn/readme.md 1:2}}\n",
			"{{#rustdoc_include ../../crates/rx_core_observer_fn/readme.md:1:1}}\n",
			"{{#include ../../crates/missing_crate/readme.md}}\n",
		),
	)
	.expect("write fn doc");
	fs::write(
		root.join("docs/standalone.md"),
		concat!(
			"{{#include ../crates/does_not_exist/readme.md:1:5}}\n",
			"{{#include ../crates/missing_space_range/readme.md 1:10}}\n",
			"{{#rustdoc_include ../crates/missing_rustdoc/lib.rs 2:8}}\n",
			"\\{{#include ../crates/escaped_missing/readme.md}}\n",
		),
	)
	.expect("write standalone doc");

	let err = lint_docs_in(&root, &[&observer_fn, &missing_observer])
		.expect_err("expected docs lint failures");
	let RxWorkspaceError::WorkspaceProblems(problems) = err else {
		panic!("expected WorkspaceProblems, got {err:?}");
	};

	let custom_problems = problems
		.problems_for_package("rx_core_observer_custom")
		.expect("missing observer doc and summary");
	assert_eq!(custom_problems.len(), 2);

	let fn_problems = problems
		.problems_for_package("rx_core_observer_fn")
		.expect("broken include in observer_fn doc");
	assert_eq!(fn_problems.len(), 1);
	assert!(
		fn_problems[0]
			.to_string()
			.contains("missing_crate/readme.md")
	);

	let standalone_problems = problems
		.problems_for_package("docs/standalone.md")
		.expect("broken includes in standalone doc");
	assert_eq!(standalone_problems.len(), 3);
	let standalone_text: String = standalone_problems
		.iter()
		.map(ToString::to_string)
		.collect::<Vec<_>>()
		.join("\n");
	assert!(standalone_text.contains("does_not_exist/readme.md:1:5"));
	assert!(standalone_text.contains("missing_space_range/readme.md"));
	assert!(standalone_text.contains("missing_rustdoc/lib.rs"));
	assert!(!standalone_text.contains("escaped_missing"));
}

#[test]
fn should_detect_missing_component_id_orphan_and_duplicate_entries_in_codecov() {
	let workspace_crates = HashSet::from(["rx_core".to_string()]);

	let missing_id_yaml = r#"
component_management:
  individual_components:
    - paths:
        - crates/rx_core/**
"#;
	let err = lint_codecov_config(&workspace_crates, missing_id_yaml)
		.expect_err("missing component_id must return structured error");
	assert!(matches!(
		err,
		RxWorkspaceError::CodecovLintParseError(CodecovLintParseError::MissingComponentId {
			index: 0
		})
	));

	let orphan_and_duplicate_yaml = r#"
component_management:
  individual_components:
    - component_id: rx_core
      paths:
        - crates/rx_core/**
    - component_id: rx_core
      paths:
        - crates/rx_core/**
    - component_id: rx_core_removed_crate
      paths:
        - crates/rx_core_removed_crate/**
"#;
	let err = lint_codecov_config(&workspace_crates, orphan_and_duplicate_yaml)
		.expect_err("orphan and duplicate codecov entries must fail");
	let RxWorkspaceError::WorkspaceProblems(problems) = err else {
		panic!("expected WorkspaceProblems, got {err:?}");
	};
	let duplicate_problems = problems
		.problems_for_package("rx_core")
		.expect("duplicate component_id must fail");
	assert_eq!(duplicate_problems.len(), 1);
	assert!(
		duplicate_problems[0]
			.to_string()
			.contains("Duplicate entry")
	);
	assert!(
		problems
			.problems_for_package("rx_core_removed_crate")
			.is_some()
	);
}

#[test]
fn should_skip_optional_transitive_feature_even_when_aggregator_lacks_group() {
	let workspace = RxWorkspace::parse_workspace().expect("workspace parses");
	let mut rx_package = workspace
		.rx_packages
		.get("rx_core_observable_iterator")
		.expect("iterator observable exists")
		.clone();

	assert!(!rx_package.package.features.contains_key("observable_fn"));
	rx_package
		.aggregator
		.package
		.features
		.remove("observable_fn");

	let mut problems = WorkspaceProblems::default();
	let mut scope = problems.scope(rx_package.package.name.as_str());
	lint_rx_package(
		&rx_package,
		&RuleIgnores::default(),
		&workspace.aggregator_packages,
		&mut scope,
	);
	assert!(problems.is_empty(), "unexpected problems: {problems}");
}

#[test]
fn should_require_license_badge_and_validate_root_rx_bevy_readme() {
	let without_license = "\
# [rx_bevy](https://github.com/AlexAegis/rx_bevy/tree/master/crates/rx_bevy)
[![crates.io](https://img.shields.io/crates/v/rx_bevy.svg)](https://crates.io/crates/rx_bevy)
[![ci](https://github.com/AlexAegis/rx_bevy/actions/workflows/ci.yml/badge.svg)](https://github.com/AlexAegis/rx_bevy/actions/workflows/ci.yml)
[![codecov](https://codecov.io/github/AlexAegis/rx_bevy/graph/badge.svg?token=hUtTGQaWMn)](https://codecov.io/github/AlexAegis/rx_bevy)
";
	let mut problems = WorkspaceProblems::default();
	let mut scope = problems.scope("rx_bevy");
	lint_readme_content("rx_bevy", without_license, &mut scope);

	let reported = problems
		.problems_for_package("rx_bevy")
		.expect("missing license badge should fail");
	assert_eq!(reported.len(), 1);
	assert!(reported[0].to_string().contains("\"license\""));
}
