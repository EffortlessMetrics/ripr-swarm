#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
//! Tests for library decorators that leave a direct call as written (#18099).

use super::owners_tests::extract_owners;
use super::returned_function::mark_returned_functions;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

const APP: &str = "import os\nfrom celery import Celery\n\napp = Celery(\"shop\")\napp.config_from_object(\"shop.settings\")\napp.autodiscover_tasks()\n";
const OWN_APP: &str = "from celery import Celery\napp = Celery(\"shop\")";

/// Whether `price` under `decorator` reads as called as written, in a module
/// that starts with `head` and next to a `shop/celery.py` that holds `app`.
fn as_written(head: &str, decorator: &str, app: &str) -> bool {
    let file = Path::new("shop/tasks.py");
    let source = format!("{head}\n\n\n{decorator}\ndef price(x):\n    return x * 2\n");
    let sources: HashMap<PathBuf, String> = [
        (file.to_path_buf(), source.clone()),
        (PathBuf::from("shop/celery.py"), app.to_string()),
    ]
    .into();
    let mut owners = extract_owners(file, &source);
    mark_returned_functions(&mut owners, file, &sources, &|_, _| true);
    owners.iter().any(|owner| {
        owner.name == "price"
            && owner.decorators.iter().all(|decorator| {
                owner
                    .returned_by_decorators
                    .iter()
                    .any(|read| read.name == *decorator)
            })
    })
}

#[test]
fn a_library_decorator_that_leaves_the_call_as_written_is_read() {
    let imported = "from shop.celery import app";
    for (head, decorator) in [
        (imported, "@app.task"),
        (imported, "@app.task()"),
        ("from .celery import app", "@app.task(queue=\"web\")"),
        (OWN_APP, "@app.task(time_limit=LIMIT, bind=False)"),
        (imported, "@app.on_after_finalize.connect"),
        ("from celery import shared_task", "@shared_task"),
        (
            "from celery import shared_task",
            "@shared_task(ignore_result=True)",
        ),
        (
            "from celery.signals import task_prerun",
            "@task_prerun.connect",
        ),
        (
            "from celery.signals import task_prerun",
            "@task_prerun.connect(weak=False)",
        ),
        (
            "from django.dispatch import receiver",
            "@receiver(saved, sender=Order)",
        ),
    ] {
        assert!(as_written(head, decorator, APP), "{head} {decorator}");
    }
}

#[test]
fn a_library_decorator_that_may_change_the_call_keeps_the_limit() {
    let shared = "from celery import shared_task";
    let signal = "from celery.signals import task_prerun";
    for (head, decorator) in [
        (shared, "@shared_task(bind=True)"),
        (shared, "@shared_task(base=Mine)"),
        (shared, "@shared_task(filter=wrap)"),
        (shared, "@shared_task(pydantic=True)"),
        (shared, "@shared_task(autoretry_for=(OSError,))"),
        (shared, "@shared_task(**OPTIONS)"),
        (shared, "@shared_task\n@other"),
        ("from shop.own import shared_task", "@shared_task"),
        (
            "from celery import shared_task\nshared_task = other",
            "@shared_task",
        ),
        (signal, "@task_prerun.connect(retry=True)"),
        (
            "from django.db.models.signals import post_save",
            "@post_save.connect",
        ),
        ("from shop.own import receiver", "@receiver(saved)"),
        ("from django.dispatch import receiver", "@receiver"),
        ("from flask import app", "@app.task"),
        ("from shop.celery import app", "@app.wrap"),
        (
            "from celery import Celery\napp = Celery(\"shop\", task_cls=Mine)",
            "@app.task",
        ),
        (
            "from celery import Celery\napp = Celery(\"shop\")\napp.Task = Mine",
            "@app.task",
        ),
        (
            "from shop.own import Celery\napp = Celery(\"shop\")",
            "@app.task",
        ),
    ] {
        assert!(!as_written(head, decorator, APP), "{head} {decorator}");
    }
    for app in [
        format!("{APP}app.Task = Mine\n"),
        format!("{APP}app = other(app)\n"),
        APP.replace("from celery import", "from shop.own import"),
        APP.replace("Celery(\"shop\")", "make_app()"),
    ] {
        assert!(
            !as_written("from shop.celery import app", "@app.task", &app),
            "{app}"
        );
    }
}

#[test]
fn a_lone_string_item_is_told_from_other_lines() {
    use super::static_limits::is_lone_string_item;
    for line in ["    'user_count',", "\"price\","] {
        assert!(is_lone_string_item(line), "{line}");
    }
    for line in [
        "'user_count'",
        "name='user_count',",
        "'a', 'b',",
        "return 'user_count'",
        "'user': count,",
        "count,",
    ] {
        assert!(!is_lone_string_item(line), "{line}");
    }
}
