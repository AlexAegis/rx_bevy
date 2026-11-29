use std::{
	collections::{HashMap, HashSet},
	fs::{self, read_to_string},
};

use cargo_metadata::camino::{Utf8Path, Utf8PathBuf};
use lazy_static::lazy_static;
use regex::Regex;
use thiserror::Error;

use crate::{RxCrateCategory, RxPackage, RxWorkspace, RxWorkspaceError, WorkspaceProblems};

lazy_static! {
	static ref RX_CRATE_CATEGORY_DOCS_DIRECTORY: HashMap<(String, RxCrateCategory), Utf8PathBuf> = {
		let mut hash_map = HashMap::<(String, RxCrateCategory), Utf8PathBuf>::new();
		hash_map.insert(
			("rx_core".to_string(), RxCrateCategory::Observable),
			"observable".into(),
		);
		hash_map.insert(
			("rx_bevy".to_string(), RxCrateCategory::Observable),
			"observable_bevy".into(),
		);
		hash_map.insert(
			("rx_core".to_string(), RxCrateCategory::Observer),
			"observer".into(),
		);
		hash_map.insert(
			("rx_bevy".to_string(), RxCrateCategory::Observer),
			"observer_bevy".into(),
		);
		hash_map.insert(
			("rx_core".to_string(), RxCrateCategory::Operator),
			"operator".into(),
		);
		hash_map.insert(
			("rx_bevy".to_string(), RxCrateCategory::Operator),
			"operator_bevy".into(),
		);
		hash_map.insert(
			("rx_core".to_string(), RxCrateCategory::Scheduler),
			"scheduler".into(),
		);
		hash_map.insert(
			("rx_bevy".to_string(), RxCrateCategory::Scheduler),
			"scheduler_bevy".into(),
		);
		hash_map.insert(
			("rx_core".to_string(), RxCrateCategory::Subject),
			"subject".into(),
		);
		hash_map.insert(
			("rx_bevy".to_string(), RxCrateCategory::Subject),
			"subject_bevy".into(),
		);
		hash_map
	};
	static ref MDBOOK_INCLUDE_REGEX: Option<Regex> =
		Regex::new(r"\{\{#(?:rustdoc_)?include\s+([^\s}]+)(?:\s+[^}]+)?\s*\}\}").ok();
}

impl RxCrateCategory {
	pub fn doc_directory(&self, aggregator_name: String) -> Option<&Utf8PathBuf> {
		RX_CRATE_CATEGORY_DOCS_DIRECTORY.get(&(aggregator_name, self.clone()))
	}
}

pub fn lint_docs() -> Result<(), RxWorkspaceError> {
	let workspace = RxWorkspace::parse_workspace()?;
	let packages: Vec<&RxPackage> = workspace.rx_packages.values().collect();
	lint_docs_in(&workspace.metadata.workspace_root, &packages)
}

pub fn lint_docs_in(
	workspace_root: &Utf8Path,
	rx_packages: &[&RxPackage],
) -> Result<(), RxWorkspaceError> {
	let docs_root = workspace_root.join("docs");
	let summary_md_path = docs_root.join("SUMMARY.md");
	let summary_md = read_to_string(&summary_md_path)
		.map_err(|_| RxWorkspaceError::MissingFile(summary_md_path))?;

	let mut workspace_problems = WorkspaceProblems::default();
	let mut checked_doc_files = HashSet::<Utf8PathBuf>::new();

	for package in rx_packages {
		let mut package_problems = workspace_problems.scope(package.package.name.as_str());

		let short_name = package.get_short_name();

		if let Some(doc_directory_path) = package
			.category
			.doc_directory(package.aggregator.package.name.to_string())
		{
			let mdbook_entry_path = doc_directory_path.join(format!("{}.md", short_name));
			let mdbook_entry_path_abs = docs_root.join(&mdbook_entry_path);

			if !mdbook_entry_path_abs.is_file() {
				package_problems
					.add_problem(DocsLintProblem::MissingDocs(mdbook_entry_path.clone()));
			} else {
				checked_doc_files.insert(mdbook_entry_path_abs.clone());
				for include_problem in
					find_missing_includes_in_file(&mdbook_entry_path_abs, workspace_root)?
				{
					package_problems.add_problem(include_problem);
				}
			}

			let summary_entry = format!("- [{short_name}]({mdbook_entry_path})");

			if !summary_md.contains(&summary_entry) {
				package_problems
					.add_problem(DocsLintProblem::MissingSummaryEntry(summary_entry.clone()));
			}
		}
	}

	if docs_root.is_dir() {
		let mut markdown_files = Vec::new();
		collect_markdown_files(&docs_root, &mut markdown_files)?;
		for doc_file in markdown_files {
			if checked_doc_files.contains(&doc_file) {
				continue;
			}
			let problems = find_missing_includes_in_file(&doc_file, workspace_root)?;
			if !problems.is_empty() {
				let label = doc_file
					.strip_prefix(workspace_root)
					.map(|p| p.as_str())
					.unwrap_or(doc_file.as_str());
				let mut file_problems = workspace_problems.scope(label);
				for problem in problems {
					file_problems.add_problem(problem);
				}
			}
		}
	}

	workspace_problems.try_into()
}

pub fn find_missing_includes_in_file(
	doc_file: &Utf8Path,
	workspace_root: &Utf8Path,
) -> Result<Vec<DocsLintProblem>, RxWorkspaceError> {
	let content = read_to_string(doc_file)
		.map_err(|_| RxWorkspaceError::MissingFile(doc_file.to_path_buf()))?;
	let Some(parent_dir) = doc_file.parent() else {
		return Ok(Vec::new());
	};

	let display_doc_file = doc_file
		.strip_prefix(workspace_root)
		.map(Utf8Path::to_path_buf)
		.unwrap_or_else(|_| doc_file.to_path_buf());

	let mut problems = Vec::new();
	if let Some(include_regex) = MDBOOK_INCLUDE_REGEX.as_ref() {
		for captures in include_regex.captures_iter(&content) {
			let Some(full_match) = captures.get(0) else {
				continue;
			};
			if content[..full_match.start()].ends_with('\\') {
				continue;
			}
			let Some(raw_target) = captures.get(1).map(|m| m.as_str()) else {
				continue;
			};
			let target_path_str = raw_target.split(':').next().unwrap_or(raw_target);
			let resolved_target = parent_dir.join(target_path_str);
			if !resolved_target.is_file() {
				problems.push(DocsLintProblem::MissingIncludeTarget {
					doc_file: display_doc_file.clone(),
					include_target: raw_target.to_string(),
				});
			}
		}
	}

	Ok(problems)
}

fn collect_markdown_files(
	dir: &Utf8Path,
	out: &mut Vec<Utf8PathBuf>,
) -> Result<(), RxWorkspaceError> {
	let entries = fs::read_dir(dir).map_err(|source| RxWorkspaceError::ReadDir {
		path: dir.to_path_buf(),
		source,
	})?;
	for entry in entries {
		let entry = entry.map_err(|source| RxWorkspaceError::ReadDir {
			path: dir.to_path_buf(),
			source,
		})?;
		let Ok(path) = Utf8PathBuf::from_path_buf(entry.path()) else {
			continue;
		};
		if path.is_dir() {
			collect_markdown_files(&path, out)?;
		} else if path.extension() == Some("md") {
			out.push(path);
		}
	}
	Ok(())
}

#[derive(Debug, Error)]
pub enum DocsLintProblem {
	#[error(
		"book md file not found at \"{0}\", it should just include the readme.md of the package."
	)]
	MissingDocs(Utf8PathBuf),
	#[error("entry \"{0}\" is missing from SUMMARY.md")]
	MissingSummaryEntry(String),
	#[error("include target \"{include_target}\" in \"{doc_file}\" does not exist")]
	MissingIncludeTarget {
		doc_file: Utf8PathBuf,
		include_target: String,
	},
}
