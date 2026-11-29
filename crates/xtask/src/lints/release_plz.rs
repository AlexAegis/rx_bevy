use std::{collections::HashSet, fs::read_to_string};

use cargo_metadata::camino::Utf8PathBuf;
use thiserror::Error;

use crate::{RxWorkspace, RxWorkspaceError, WorkspaceProblems};

pub fn lint_release_plz() -> Result<(), RxWorkspaceError> {
	let workspace = RxWorkspace::parse_workspace()?;

	let release_plz_path: Utf8PathBuf = "release-plz.toml".into();
	let release_plz_path_abs = workspace.metadata.workspace_root.join(&release_plz_path);
	let release_plz_contents = read_to_string(&release_plz_path_abs)
		.map_err(|_| RxWorkspaceError::MissingFile(release_plz_path))?;

	let workspace_package_names: HashSet<String> = workspace
		.workspace_packages_by_id
		.values()
		.filter(|p| p.name.starts_with("rx_core") || p.name.starts_with("rx_bevy"))
		.map(|p| p.name.to_string())
		.collect();

	lint_release_plz_config(&workspace_package_names, &release_plz_contents)
}

pub fn lint_release_plz_config(
	workspace_package_names: &HashSet<String>,
	release_plz_contents: &str,
) -> Result<(), RxWorkspaceError> {
	let parsed_packages = parse_release_plz(release_plz_contents)?;

	let mut workspace_problems = WorkspaceProblems::default();
	let mut seen_names = HashSet::<&str>::with_capacity(parsed_packages.len());

	for entry in &parsed_packages {
		let mut package_problems = workspace_problems.scope(entry.name.as_str());
		if !seen_names.insert(entry.name.as_str()) {
			package_problems.add_problem(ReleasePlzLintProblem::DuplicateEntry {
				package: entry.name.clone(),
			});
		}

		if workspace_package_names.contains(&entry.name) {
			let expected_version_group = if entry.name.starts_with("rx_bevy") {
				"rx_bevy"
			} else {
				"rx_core"
			};
			let expected_tag = if entry.name.starts_with("rx_bevy") {
				"v{{ version }}"
			} else {
				"core-v{{ version }}"
			};

			if entry.version_group.as_deref() != Some(expected_version_group) {
				package_problems.add_problem(ReleasePlzLintProblem::WrongVersionGroup {
					package: entry.name.clone(),
					expected: expected_version_group.to_string(),
					found: entry.version_group.clone(),
				});
			}

			if entry.git_tag_name.as_deref() != Some(expected_tag) {
				package_problems.add_problem(ReleasePlzLintProblem::WrongGitTagName {
					package: entry.name.clone(),
					expected: expected_tag.to_string(),
					found: entry.git_tag_name.clone(),
				});
			}
		} else {
			package_problems.add_problem(ReleasePlzLintProblem::OrphanEntry {
				package: entry.name.clone(),
			});
		}
	}

	for package_name in workspace_package_names {
		if !seen_names.contains(package_name.as_str()) {
			workspace_problems.add_problem_for_package(
				package_name.as_str(),
				ReleasePlzLintProblem::MissingEntry {
					expected: format!("name = \"{}\"", package_name),
				},
			);
		}
	}

	workspace_problems.try_into()
}

#[derive(Debug, PartialEq, Eq)]
pub struct ReleasePlzPackage {
	pub name: String,
	pub version_group: Option<String>,
	pub git_tag_name: Option<String>,
}

pub fn parse_release_plz(contents: &str) -> Result<Vec<ReleasePlzPackage>, ReleasePlzParseError> {
	let table = contents.parse::<toml::Table>()?;
	let Some(packages_value) = table.get("package") else {
		return Ok(Vec::new());
	};
	let Some(entries) = packages_value.as_array() else {
		return Err(ReleasePlzParseError::PackagesNotAnArray);
	};

	let mut packages = Vec::with_capacity(entries.len());
	for (index, entry) in entries.iter().enumerate() {
		let Some(entry_table) = entry.as_table() else {
			return Err(ReleasePlzParseError::PackageEntryNotTable { index });
		};

		let name = match entry_table.get("name") {
			None => return Err(ReleasePlzParseError::MissingPackageName { index }),
			Some(value) => match value.as_str() {
				Some(name) if !name.is_empty() => name.to_string(),
				Some(_) => return Err(ReleasePlzParseError::EmptyPackageName { index }),
				None => {
					return Err(ReleasePlzParseError::InvalidFieldType {
						index,
						field: "name",
					});
				}
			},
		};

		let version_group = match entry_table.get("version_group") {
			None => None,
			Some(value) => match value.as_str() {
				Some(group) => Some(group.to_string()),
				None => {
					return Err(ReleasePlzParseError::InvalidFieldType {
						index,
						field: "version_group",
					});
				}
			},
		};

		let git_tag_name = match entry_table.get("git_tag_name") {
			None => None,
			Some(value) => match value.as_str() {
				Some(tag) => Some(tag.to_string()),
				None => {
					return Err(ReleasePlzParseError::InvalidFieldType {
						index,
						field: "git_tag_name",
					});
				}
			},
		};

		packages.push(ReleasePlzPackage {
			name,
			version_group,
			git_tag_name,
		});
	}

	Ok(packages)
}

#[derive(Debug, Error)]
pub enum ReleasePlzParseError {
	#[error("failed to parse release-plz.toml: {0}")]
	ParseConfig(#[from] toml::de::Error),
	#[error("`package` in release-plz.toml must be an array of tables")]
	PackagesNotAnArray,
	#[error("[[package]] entry at index {index} in release-plz.toml must be a table")]
	PackageEntryNotTable { index: usize },
	#[error("[[package]] entry at index {index} in release-plz.toml is missing `name`")]
	MissingPackageName { index: usize },
	#[error("[[package]] entry at index {index} in release-plz.toml has an empty `name`")]
	EmptyPackageName { index: usize },
	#[error("[[package]] entry at index {index} in release-plz.toml has non-string `{field}`")]
	InvalidFieldType { index: usize, field: &'static str },
}

#[derive(Debug, Error)]
pub enum ReleasePlzLintProblem {
	#[error("Entry missing from release-plz.toml. Please add: {expected}")]
	MissingEntry { expected: String },
	#[error("Duplicate entry \"{package}\" in release-plz.toml")]
	DuplicateEntry { package: String },
	#[error("Wrong version_group for {package}. expected: {expected} found: {found:?}")]
	WrongVersionGroup {
		package: String,
		expected: String,
		found: Option<String>,
	},
	#[error("Wrong git_tag_name for {package}. expected: {expected} found: {found:?}")]
	WrongGitTagName {
		package: String,
		expected: String,
		found: Option<String>,
	},
	#[error("Orphan entry \"{package}\" in release-plz.toml does not match any workspace crate")]
	OrphanEntry { package: String },
}
