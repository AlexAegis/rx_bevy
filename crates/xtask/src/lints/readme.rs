use std::fs::read_to_string;
use thiserror::Error;

use crate::{RxWorkspace, RxWorkspaceError, WorkspaceProblemPackageScope, WorkspaceProblems};

pub const CI_BADGE: &str = "[![ci](https://github.com/AlexAegis/rx_bevy/actions/workflows/ci.yml/badge.svg)](https://github.com/AlexAegis/rx_bevy/actions/workflows/ci.yml)";
pub const LICENSE_BADGE: &str = "[![license](https://img.shields.io/badge/license-MIT-blue.svg)](https://github.com/AlexAegis/rx_bevy?tab=MIT-1-ov-file)";
pub const ROOT_CODECOV_BADGE: &str = "[![codecov](https://codecov.io/github/AlexAegis/rx_bevy/graph/badge.svg?token=hUtTGQaWMn)](https://codecov.io/github/AlexAegis/rx_bevy)";

pub fn lint_readme() -> Result<(), RxWorkspaceError> {
	let workspace = RxWorkspace::parse_workspace()?;

	let mut workspace_problems = WorkspaceProblems::default();

	for package in workspace.workspace_packages_by_id.values() {
		if !(package.name.starts_with("rx_core") || package.name.starts_with("rx_bevy")) {
			continue;
		}

		let mut package_problems = workspace_problems.scope(package.name.as_str());

		let readme_md_path = package.readme().or_else(|| {
			package
				.manifest_path
				.parent()
				.map(|parent| parent.join("readme.md"))
		});

		let Some(readme_md_path) = readme_md_path else {
			package_problems.add_problem(ReadmeLintProblem::NoReadmeFile);
			continue;
		};

		let Ok(readme_md) = read_to_string(readme_md_path) else {
			package_problems.add_problem(ReadmeLintProblem::NoReadmeFile);
			continue;
		};

		lint_readme_content(package.name.as_str(), &readme_md, &mut package_problems);
	}

	workspace_problems.try_into()
}

pub fn lint_readme_content(
	package_name: &str,
	readme_md: &str,
	package_problems: &mut WorkspaceProblemPackageScope,
) {
	let stripped_package_name = if (package_name.starts_with("rx_core_")
		|| package_name.starts_with("rx_bevy_"))
		&& package_name != "rx_core_common"
		&& package_name != "rx_bevy_common"
		&& package_name != "rx_core_testing"
	{
		&package_name[8..]
	} else {
		package_name
	};

	let title = format!(
		"# [{stripped_package_name}](https://github.com/AlexAegis/rx_bevy/tree/master/crates/{package_name})"
	);

	if !readme_md.contains(&title) {
		package_problems.add_problem(ReadmeLintProblem::MissingTitle { title });
	}

	let crates_io_badge = format!(
		"[![crates.io](https://img.shields.io/crates/v/{package_name}.svg)](https://crates.io/crates/{package_name})"
	);

	if !readme_md.contains(&crates_io_badge) {
		package_problems.add_problem(ReadmeLintProblem::MissingBadge {
			badge_name: "crates_io".to_string(),
			badge: crates_io_badge,
		});
	}

	if !readme_md.contains(CI_BADGE) {
		package_problems.add_problem(ReadmeLintProblem::MissingBadge {
			badge_name: "ci".to_string(),
			badge: CI_BADGE.to_string(),
		});
	}

	let codecov_badge = if package_name == "rx_bevy" {
		ROOT_CODECOV_BADGE.to_string()
	} else {
		format!(
			"[![codecov](https://codecov.io/github/AlexAegis/rx_bevy/graph/badge.svg?token=hUtTGQaWMn&component={package_name})](https://app.codecov.io/github/AlexAegis/rx_bevy?components%5B0%5D={package_name})"
		)
	};

	if !readme_md.contains(&codecov_badge) {
		package_problems.add_problem(ReadmeLintProblem::MissingBadge {
			badge_name: "codecov".to_string(),
			badge: codecov_badge,
		});
	}

	if !readme_md.contains(LICENSE_BADGE) {
		package_problems.add_problem(ReadmeLintProblem::MissingBadge {
			badge_name: "license".to_string(),
			badge: LICENSE_BADGE.to_string(),
		});
	}
}

#[derive(Debug, Error)]
pub enum ReadmeLintProblem {
	#[error("package has no readme file")]
	NoReadmeFile,
	#[error("Missing title! Please add:\n{title}")]
	MissingTitle { title: String },
	#[error("Badge \"{badge_name}\" is missing from the readme. Please add:\n{badge}")]
	MissingBadge { badge_name: String, badge: String },
}
