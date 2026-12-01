use cargo_metadata::camino::Utf8PathBuf;
use std::{
	collections::{HashMap, HashSet},
	fs,
};
use thiserror::Error;
use yaml_rust2::{ScanError, Yaml, YamlLoader};

use crate::{RxWorkspace, RxWorkspaceError, WorkspaceProblems};

pub const CODECOV_IGNORED_PACKAGES: [&str; 3] = ["xtask", "examples_common", "mdbook-crate-links"];

pub fn lint_codecov() -> Result<(), RxWorkspaceError> {
	let rx_workspace = RxWorkspace::parse_workspace()?;

	let codecov_yml_path: Utf8PathBuf = "codecov.yml".into();
	let codecov_yml_path_abs = rx_workspace.metadata.workspace_root.join(&codecov_yml_path);
	let raw_config = fs::read_to_string(&codecov_yml_path_abs)
		.map_err(|_| RxWorkspaceError::MissingFile(codecov_yml_path))?;

	let workspace_package_names: HashSet<String> = rx_workspace
		.workspace_packages_by_id
		.values()
		.filter(|p| !CODECOV_IGNORED_PACKAGES.contains(&p.name.as_str()))
		.map(|p| p.name.to_string())
		.collect();

	lint_codecov_config(&workspace_package_names, &raw_config)
}

pub fn lint_codecov_config(
	workspace_package_names: &HashSet<String>,
	raw_config: &str,
) -> Result<(), RxWorkspaceError> {
	let codecov_yml = parse_yaml(raw_config)?;

	let individual_components = &codecov_yml["component_management"]["individual_components"];
	let components = match individual_components {
		Yaml::Array(arr) => arr,
		_ => return Err(CodecovLintParseError::IndividualComponentsIsNotAnArray.into()),
	};

	let mut workspace_problems = WorkspaceProblems::default();
	let mut components_by_id = HashMap::<&str, &Yaml>::with_capacity(components.len());
	for (index, component) in components.iter().enumerate() {
		let component_id = component["component_id"]
			.as_str()
			.ok_or(CodecovLintParseError::MissingComponentId { index })?;
		if components_by_id.insert(component_id, component).is_some() {
			workspace_problems.add_problem_for_package(
				component_id,
				CodecovLintProblems::DuplicateComponent(component_id.to_string()),
			);
		}
	}

	for package_name in workspace_package_names {
		let mut package_problems = workspace_problems.scope(package_name.as_str());

		if let Some(package_component) = components_by_id.get(package_name.as_str()) {
			let paths_array = &package_component["paths"];
			match paths_array {
				Yaml::Array(paths) => {
					if let Some(path) = paths.first().and_then(|path| path.as_str()) {
						let should_be_path = format!("crates/{}/**", package_name);
						if path != should_be_path {
							package_problems.add_problem(CodecovLintProblems::IncorrectPath(
								path.to_string(),
								should_be_path,
							));
						}
					} else {
						package_problems.add_problem(CodecovLintProblems::MalformedPaths);
					}
				}
				_ => {
					package_problems.add_problem(CodecovLintProblems::MalformedPaths);
				}
			}
		} else {
			package_problems.add_problem(CodecovLintProblems::MissingComponent);
		}
	}

	for component_id in components_by_id.keys() {
		if !workspace_package_names.contains(*component_id) {
			workspace_problems.add_problem_for_package(
				*component_id,
				CodecovLintProblems::OrphanComponent((*component_id).to_string()),
			);
		}
	}

	workspace_problems.try_into()
}

fn parse_yaml(raw_config: &str) -> Result<Yaml, CodecovLintParseError> {
	let documents =
		YamlLoader::load_from_str(raw_config).map_err(CodecovLintParseError::ParseConfig)?;
	documents
		.into_iter()
		.find(|doc| !doc.is_badvalue() && !doc.is_null())
		.ok_or(CodecovLintParseError::EmptyConfig)
}

#[derive(Debug, Error)]
pub enum CodecovLintParseError {
	#[error("failed to parse codecov.yml")]
	ParseConfig(#[source] ScanError),
	#[error("codecov.yml does not contain any YAML documents")]
	EmptyConfig,
	#[error("codecov.yml does not have a `component_management.individual_components` array")]
	IndividualComponentsIsNotAnArray,
	#[error("individual_components[{index}] in codecov.yml is missing a string `component_id`")]
	MissingComponentId { index: usize },
}

#[derive(Debug, Error)]
pub enum CodecovLintProblems {
	#[error("Missing entry from codecov.yml")]
	MissingComponent,
	#[error("Entry in codecov.yml has malformed `paths`")]
	MalformedPaths,
	#[error("Incorrect path in codecov.yml \"{0}\" should be: \"{1}\"")]
	IncorrectPath(String, String),
	#[error("Orphan entry \"{0}\" in codecov.yml does not match any workspace crate")]
	OrphanComponent(String),
	#[error("Duplicate entry \"{0}\" in codecov.yml")]
	DuplicateComponent(String),
}
