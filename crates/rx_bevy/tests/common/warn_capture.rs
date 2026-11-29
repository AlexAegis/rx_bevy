use std::sync::{Arc, Mutex};

use bevy::log::{
	Level,
	tracing::{
		Event, Metadata, Subscriber as TracingSubscriber,
		field::{Field, Visit},
		span::{Attributes, Id, Record},
		subscriber::with_default,
	},
};

struct MessageVisitor(String);

impl Visit for MessageVisitor {
	fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
		if field.name() == "message" {
			self.0 = format!("{value:?}");
		}
	}

	fn record_str(&mut self, field: &Field, value: &str) {
		if field.name() == "message" {
			self.0 = value.to_string();
		}
	}
}

struct WarnCollector {
	messages: Arc<Mutex<Vec<String>>>,
}

impl TracingSubscriber for WarnCollector {
	fn enabled(&self, metadata: &Metadata<'_>) -> bool {
		*metadata.level() == Level::WARN
	}

	fn new_span(&self, _span: &Attributes<'_>) -> Id {
		Id::from_u64(1)
	}

	fn record(&self, _span: &Id, _values: &Record<'_>) {}

	fn record_follows_from(&self, _span: &Id, _follows: &Id) {}

	fn event(&self, event: &Event<'_>) {
		if *event.metadata().level() != Level::WARN {
			return;
		}
		let mut visitor = MessageVisitor(String::new());
		event.record(&mut visitor);
		if let Ok(mut messages) = self.messages.lock() {
			messages.push(visitor.0);
		}
	}

	fn enter(&self, _span: &Id) {}

	fn exit(&self, _span: &Id) {}
}

pub(crate) fn capture_warnings<T>(f: impl FnOnce() -> T) -> (T, Vec<String>) {
	let messages = Arc::new(Mutex::new(Vec::new()));
	let collector = WarnCollector {
		messages: messages.clone(),
	};
	let result = with_default(collector, f);
	let captured = messages.lock().unwrap().clone();
	(result, captured)
}
