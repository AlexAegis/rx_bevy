use rx_core::prelude::*;

/// The [ErrorBoundaryOperator] enforces `Never` as the upstream error type so
/// pipelines fail to compile if errors were not handled earlier.
fn main() {
	let _s = (1..=5)
		.into_observable()
		.map(|i| i * 2)
		.error_boundary()
		.subscribe(PrintObserver::new("error_boundary_operator"));

	// This cannot compile as relative to the `error_boundary` operator,
	// upstream's error type is not `Never`.
	// let _s2 = throw("error".to_string())
	// 	.map(|i| i)
	// 	.error_boundary()
	// 	.subscribe(PrintObserver::new("error_boundary_operator"));

	let _s3 = throw("error".to_string())
		.map(|i| i)
		.into_result()
		.error_boundary()
		.subscribe(PrintObserver::new("error_boundary_operator"));
}
