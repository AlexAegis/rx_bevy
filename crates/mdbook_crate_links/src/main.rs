use clap::{Parser, Subcommand};
use mdbook_preprocessor::book::{Book, BookItem};
use mdbook_preprocessor::errors::Result;
use mdbook_preprocessor::{Preprocessor, PreprocessorContext};
use regex::{Captures, Regex};
use std::io;
use std::process;
use std::sync::LazyLock;

static GITHUB_CRATE_LINK_PATTERN: LazyLock<Option<Regex>> = LazyLock::new(|| {
	Regex::new(
		r"https://github\.com/AlexAegis/rx_bevy/tree/[^/]+/crates/(rx_(?:core|bevy)_([a-z]+)_([a-z_]+))([)#\s]|$)",
	)
	.ok()
});

static BEVY_DESTINATION_LINK_PATTERN: LazyLock<Option<Regex>> = LazyLock::new(|| {
	Regex::new(
		r"https://github\.com/AlexAegis/rx_bevy/blob/[^/]+/crates/rx_bevy_common/src/observer/(entity_destination|resource_destination)\.rs([)\s]|$)",
	)
	.ok()
});

/// An mdbook preprocessor that rewrites GitHub crate links to internal book links.
///
/// This is useful when readme files are included in the book via `{{#include ...}}`,
/// as links in those readmes typically point to GitHub but should point to other
/// pages within the book when rendered.
#[derive(Parser)]
#[command(name = "mdbook-crate-links")]
#[command(about = "An mdbook preprocessor that rewrites GitHub crate links to internal book links")]
struct Cli {
	#[command(subcommand)]
	command: Option<Commands>,
}

#[derive(Subcommand)]
enum Commands {
	/// Check if the preprocessor supports a renderer
	Supports { renderer: String },
}

fn main() {
	let cli = Cli::parse();

	match cli.command {
		Some(Commands::Supports { renderer }) => {
			if renderer == "html" || renderer == "markdown" {
				process::exit(0);
			} else {
				process::exit(1);
			}
		}
		None => {
			if let Err(e) = handle_preprocessing() {
				eprintln!("Error during preprocessing: {}", e);
				process::exit(1);
			}
		}
	}
}

fn handle_preprocessing() -> Result<()> {
	let (ctx, book) = mdbook_preprocessor::parse_input(io::stdin())?;

	let processed_book = CrateLinkPreprocessor.run(&ctx, book)?;

	serde_json::to_writer(io::stdout(), &processed_book)?;

	Ok(())
}

struct CrateLinkPreprocessor;

impl Preprocessor for CrateLinkPreprocessor {
	fn name(&self) -> &str {
		"crate-links"
	}

	fn run(&self, _ctx: &PreprocessorContext, mut book: Book) -> Result<Book> {
		book.for_each_mut(|item| {
			if let BookItem::Chapter(chapter) = item
				&& let Some(path) = &chapter.path
			{
				let depth = path.components().count().saturating_sub(1);
				let prefix = if depth == 0 {
					String::new()
				} else {
					"../".repeat(depth)
				};
				let current_chapter = path.to_string_lossy().replace('\\', "/");

				chapter.content =
					rewrite_crate_links(&chapter.content, &prefix, Some(&current_chapter));
			}
		});

		Ok(book)
	}

	fn supports_renderer(&self, renderer: &str) -> Result<bool> {
		Ok(renderer == "html" || renderer == "markdown")
	}
}

/// Rewrites GitHub crate root and Bevy destination links to internal book links.
///
/// Matches exact crate root URLs like:
/// - `https://github.com/AlexAegis/rx_bevy/tree/master/crates/rx_core_operator_map`
/// - `https://github.com/AlexAegis/rx_bevy/tree/master/crates/rx_core_observable_just`
/// - `https://github.com/AlexAegis/rx_bevy/tree/master/crates/rx_bevy_observable_event`
///
/// And Bevy destination source URLs like:
/// - `https://github.com/AlexAegis/rx_bevy/blob/master/crates/rx_bevy_common/src/observer/entity_destination.rs`
/// - `https://github.com/AlexAegis/rx_bevy/blob/master/crates/rx_bevy_common/src/observer/resource_destination.rs`
///
/// Skips links pointing into crate subpaths (for example `/src/lib.rs`) and skips
/// self-links whose target equals `current_chapter`.
fn rewrite_crate_links(content: &str, prefix: &str, current_chapter: Option<&str>) -> String {
	let after_crates = match GITHUB_CRATE_LINK_PATTERN.as_ref() {
		Some(pattern) => pattern
			.replace_all(content, |caps: &Captures| {
				let package_prefix = if caps[1].starts_with("rx_bevy_") {
					"rx_bevy"
				} else {
					"rx_core"
				};
				let category = &caps[2];
				let name = &caps[3];
				let boundary = &caps[4];

				let book_relative = match (package_prefix, category) {
					("rx_core", "observable") => Some(format!("observable/{name}.md")),
					("rx_core", "operator") => Some(format!("operator/{name}.md")),
					("rx_core", "observer") => Some(format!("observer/{name}.md")),
					("rx_core", "subject") => Some(format!("subject/{name}.md")),
					("rx_core", "scheduler") => Some(format!("scheduler/{name}.md")),
					("rx_bevy", "observable") => Some(format!("observable_bevy/{name}.md")),
					_ => None,
				};

				match book_relative {
					Some(relative) if current_chapter != Some(relative.as_str()) => {
						format!("{prefix}{relative}{boundary}")
					}
					_ => caps[0].to_string(),
				}
			})
			.into_owned(),
		None => content.to_string(),
	};

	match BEVY_DESTINATION_LINK_PATTERN.as_ref() {
		Some(pattern) => pattern
			.replace_all(&after_crates, |caps: &Captures| {
				let name = &caps[1];
				let boundary = &caps[2];
				let relative = format!("observer_bevy/{name}.md");

				if current_chapter == Some(relative.as_str()) {
					caps[0].to_string()
				} else {
					format!("{prefix}{relative}{boundary}")
				}
			})
			.into_owned(),
		None => after_crates,
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn test_rewrite_operator_link() {
		let content = r#"See [MapOperator](https://github.com/AlexAegis/rx_bevy/tree/master/crates/rx_core_operator_map) for details."#;
		let result = rewrite_crate_links(content, "../", Some("operator/filter.md"));
		assert_eq!(
			result,
			r#"See [MapOperator](../operator/map.md) for details."#
		);
	}

	#[test]
	fn test_rewrite_observable_link() {
		let content = r#"- [JustObservable](https://github.com/AlexAegis/rx_bevy/tree/master/crates/rx_core_observable_just)"#;
		let result = rewrite_crate_links(content, "", Some("introduction.md"));
		assert_eq!(result, r#"- [JustObservable](observable/just.md)"#);
	}

	#[test]
	fn test_rewrite_subject_link() {
		let content = r#"[BehaviorSubject](https://github.com/AlexAegis/rx_bevy/tree/master/crates/rx_core_subject_behavior)"#;
		let result = rewrite_crate_links(content, "../", Some("subject/publish.md"));
		assert_eq!(result, r#"[BehaviorSubject](../subject/behavior.md)"#);
	}

	#[test]
	fn test_rewrite_bevy_observable_link() {
		let content = r#"[EventObservable](https://github.com/AlexAegis/rx_bevy/tree/master/crates/rx_bevy_observable_event)"#;
		let result = rewrite_crate_links(content, "", Some("introduction.md"));
		assert_eq!(result, r#"[EventObservable](observable_bevy/event.md)"#);
	}

	#[test]
	fn test_rewrite_multiple_links() {
		let content = r#"
## See Also

- [PublishSubject](https://github.com/AlexAegis/rx_bevy/tree/master/crates/rx_core_subject_publish) -
  Forwards observed signals.
- [AsyncSubject](https://github.com/AlexAegis/rx_bevy/tree/master/crates/rx_core_subject_async) -
  Reduces observed values.
"#;
		let result = rewrite_crate_links(content, "../", Some("subject/behavior.md"));
		assert!(result.contains("(../subject/publish.md)"));
		assert!(result.contains("(../subject/async.md)"));
	}

	#[test]
	fn test_preserves_non_crate_links() {
		let content = r#"
[Documentation](https://docs.rs/rx_bevy)
[CI](https://github.com/AlexAegis/rx_bevy/actions/workflows/ci.yml)
"#;
		let result = rewrite_crate_links(content, "../", Some("operator/map.md"));
		assert_eq!(result, content);
	}

	#[test]
	fn test_compound_operator_names() {
		let content = r#"[FilterMapOperator](https://github.com/AlexAegis/rx_bevy/tree/master/crates/rx_core_operator_filter_map)"#;
		let result = rewrite_crate_links(content, "", Some("introduction.md"));
		assert_eq!(result, r#"[FilterMapOperator](operator/filter_map.md)"#);
	}

	#[test]
	fn test_skips_h1_self_link_on_own_chapter() {
		let content = "\
# [operator_map](https://github.com/AlexAegis/rx_bevy/tree/master/crates/rx_core_operator_map)

See [FilterOperator](https://github.com/AlexAegis/rx_bevy/tree/master/crates/rx_core_operator_filter).
";
		let result = rewrite_crate_links(content, "../", Some("operator/map.md"));
		assert!(result.contains(
			"# [operator_map](https://github.com/AlexAegis/rx_bevy/tree/master/crates/rx_core_operator_map)"
		));
		assert!(result.contains("See [FilterOperator](../operator/filter.md)."));
	}

	#[test]
	fn test_preserves_crate_subpath_links() {
		let content = "See [source](https://github.com/AlexAegis/rx_bevy/tree/master/crates/rx_core_operator_map/src/lib.rs) and [anchor](https://github.com/AlexAegis/rx_bevy/tree/master/crates/rx_core_operator_map#usage).";
		let result = rewrite_crate_links(content, "../", Some("operator/filter.md"));
		assert!(result.contains(
			"(https://github.com/AlexAegis/rx_bevy/tree/master/crates/rx_core_operator_map/src/lib.rs)"
		));
		assert!(result.contains("(../operator/map.md#usage)"));
	}

	#[test]
	fn test_rewrites_bevy_destination_links_and_skips_self() {
		let content = "\
- [EntityDestination](https://github.com/AlexAegis/rx_bevy/blob/master/crates/rx_bevy_common/src/observer/entity_destination.rs)
- [ResourceDestination](https://github.com/AlexAegis/rx_bevy/blob/master/crates/rx_bevy_common/src/observer/resource_destination.rs)
";
		let from_root = rewrite_crate_links(content, "", Some("introduction.md"));
		assert!(from_root.contains("(observer_bevy/entity_destination.md)"));
		assert!(from_root.contains("(observer_bevy/resource_destination.md)"));

		let from_entity =
			rewrite_crate_links(content, "../", Some("observer_bevy/entity_destination.md"));
		assert!(from_entity.contains(
			"(https://github.com/AlexAegis/rx_bevy/blob/master/crates/rx_bevy_common/src/observer/entity_destination.rs)"
		));
		assert!(from_entity.contains("(../observer_bevy/resource_destination.md)"));
	}

	#[test]
	fn test_preserves_bevy_destination_source_line_anchors() {
		let content = "\
- [EntityDestination source](https://github.com/AlexAegis/rx_bevy/blob/master/crates/rx_bevy_common/src/observer/entity_destination.rs#L12)
- [ResourceDestination lines](https://github.com/AlexAegis/rx_bevy/blob/master/crates/rx_bevy_common/src/observer/resource_destination.rs#L5-L10)
";
		let result = rewrite_crate_links(content, "", Some("introduction.md"));
		assert_eq!(result, content);
	}
}
