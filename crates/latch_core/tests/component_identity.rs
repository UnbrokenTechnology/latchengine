use latch_core::{
    define_component,
    ecs::{register_component_with_id, Component},
};
use std::process::Command;

#[derive(Clone, Copy)]
#[repr(transparent)]
struct First(u32);
define_component!(First, "test.first");
#[derive(Clone, Copy)]
#[repr(transparent)]
struct Second(u32);
define_component!(Second, "test.second");

#[test]
fn stable_names_in_fresh_registries() {
    if let Ok(order) = std::env::var("LATCH_TEST_REGISTRATION_ORDER") {
        let ids = if order == "forward" {
            (First::id(), Second::id())
        } else {
            let second = Second::id();
            (First::id(), second)
        };
        assert_eq!(ids, (0x940c6c25, 0x1af7aab9));
        return;
    }
    for order in ["forward", "reverse"] {
        let result = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "stable_names_in_fresh_registries"])
            .env("LATCH_TEST_REGISTRATION_ORDER", order)
            .output()
            .unwrap();
        assert!(result.status.success(), "{result:?}");
    }
}

#[test]
fn conflicts_name_both_components_and_leave_the_registry_usable() {
    let id = First::id();
    let panic = std::panic::catch_unwind(|| {
        register_component_with_id(id, "test.other", 4, 4, 4, true, vec![]);
    })
    .unwrap_err();
    let message = panic.downcast_ref::<String>().unwrap();
    assert!(
        message.contains("test.first") && message.contains("test.other"),
        "{message}"
    );
    assert_eq!(Second::id(), 0x1af7aab9);
}

#[test]
#[should_panic(expected = "names two Rust types")]
fn same_size_is_not_the_same_rust_type() {
    #[repr(transparent)]
    struct Alias(u32);
    define_component!(Alias, "test.first");
    First::id();
    Alias::component_id();
}
