use std::sync::{Arc, Mutex, RwLock, Weak};

use rx_core::prelude::*;

fn assert_same_type<A, B>()
where
	A: 'static,
	B: 'static,
{
	assert_eq!(std::any::TypeId::of::<A>(), std::any::TypeId::of::<B>());
}

#[test]
fn should_forward_primary_category_for_arc_mutex_rwlock_and_weak_wrappers() {
	assert_same_type::<
		<Arc<Mutex<PublishSubject<i32>>> as WithPrimaryCategory>::PrimaryCategory,
		PrimaryCategorySubject,
	>();
	assert_same_type::<
		<Arc<RwLock<PublishSubject<i32>>> as WithPrimaryCategory>::PrimaryCategory,
		PrimaryCategorySubject,
	>();
	assert_same_type::<
		<Weak<Mutex<PublishSubject<i32>>> as WithPrimaryCategory>::PrimaryCategory,
		PrimaryCategorySubject,
	>();

	assert_same_type::<
		<Arc<Mutex<JustObservable<i32>>> as WithPrimaryCategory>::PrimaryCategory,
		PrimaryCategoryObservable,
	>();
	assert_same_type::<
		<Arc<RwLock<JustObservable<i32>>> as WithPrimaryCategory>::PrimaryCategory,
		PrimaryCategoryObservable,
	>();
	assert_same_type::<
		<Weak<Mutex<JustObservable<i32>>> as WithPrimaryCategory>::PrimaryCategory,
		PrimaryCategoryObservable,
	>();
}
