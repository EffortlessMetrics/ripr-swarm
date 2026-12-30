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
    as_written_beside(head, decorator, app, &[], "")
}

/// [`as_written`] with `others` as further files and `tail` at the end of the
/// module.
fn as_written_beside(
    head: &str,
    decorator: &str,
    app: &str,
    others: &[(&str, &str)],
    tail: &str,
) -> bool {
    let file = Path::new("shop/tasks.py");
    let source = format!("{head}\n\n\n{decorator}\ndef price(x):\n    return x * 2\n{tail}");
    let mut sources: HashMap<PathBuf, String> = [
        (file.to_path_buf(), source.clone()),
        (PathBuf::from("shop/celery.py"), app.to_string()),
    ]
    .into();
    for (file, source) in others {
        sources.insert(PathBuf::from(file), source.to_string());
    }
    let mut owners = extract_owners(file, &source);
    mark_returned_functions(
        &mut owners,
        file,
        &sources,
        &|_, _| true,
        &Default::default(),
    );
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
fn a_file_that_may_change_what_a_task_runs_keeps_the_limit() {
    let app = ("from shop.celery import app", "@app.task");
    let shared = ("from celery import shared_task", "@shared_task");
    let signal = (
        "from celery.signals import task_prerun",
        "@task_prerun.connect",
    );
    let read = |(head, decorator): (&str, &str), file: &str, source: &str| {
        as_written_beside(head, decorator, APP, &[(file, source)], "")
    };
    // A task class of an application's own, wherever it is set. A signal
    // handler is no task.
    for (file, source) in [
        ("conftest.py", "app = Celery(\"s\", task_cls=Mine)\n"),
        ("shop/boot.py", "def make(app):\n    app.Task = Mine\n"),
        ("shop/boot.py", "app.Task, app.other = Mine, 1\n"),
        ("shop/boot.py", "setattr(app, \"Task\", Mine)\n"),
        ("shop/boot.py", "celery.Task.__call__ = traced\n"),
    ] {
        assert!(!read(app, file, source), "{source}");
        assert!(!read(shared, file, source), "{source}");
        assert!(read(signal, file, source), "{source}");
    }
    // `price.run` replaced, in a test or by a script.
    for source in [
        "from shop.tasks import price\n\n\ndef test_price():\n    price.run = fake\n",
        "from shop.tasks import price\n\n\ndef test_price():\n    old, price.run = price.run, fake\n",
        "from shop.tasks import price as task\ntask.run = fake\n",
        "from shop import tasks\nsetattr(tasks.price, \"run\", fake)\n",
        "from shop.tasks import price\nvars(price)['run'] = fake\n",
    ] {
        assert!(!read(shared, "tests/test_tasks.py", source), "{source}");
    }
    assert!(!as_written_beside(
        shared.0,
        shared.1,
        APP,
        &[],
        "price.run = other\n"
    ));
    // `app.task` replaced from another file. That is not `@shared_task`, and a
    // `task` of another object is not the application's.
    for source in [
        "import shop.celery\nshop.celery.app.task = plain\n",
        "from shop.celery import app\napp.other, app.task = 1, plain\n",
        "from shop.celery import app\nsetattr(app, \"task\", plain)\n",
        "from shop.celery import app\nvars(app)[\"task\"] = plain\n",
    ] {
        assert!(!read(app, "shop/boot.py", source), "{source}");
        assert!(read(shared, "shop/boot.py", source), "{source}");
    }
    for source in [
        "from shop.celery import app\nself.task = app.task(run)\n",
        "from shop.celery import app\nassert app.task == mapp.task\nmapp.task = plain\n",
    ] {
        assert!(read(app, "shop/boot.py", source), "{source}");
    }
    // Another task of the same name. Celery keeps one of the two.
    let named = ("from celery import shared_task", "@shared_task(name=\"p\")");
    let computed = ("from celery import shared_task", "@shared_task(name=P)");
    for source in [
        "@shared_task(name=\"p\")\ndef older(n):\n    return n\n",
        "@app.task(bind=True, name='p')\ndef older(self, n):\n    return n\n",
    ] {
        assert!(!read(named, "shop/older.py", source), "{source}");
        assert!(read(shared, "shop/older.py", source), "{source}");
    }
    let automatic = "@shared_task(name=\"shop.tasks.price\")\ndef older(n):\n    return n\n";
    assert!(!read(shared, "shop/older.py", automatic));
    let other = "@shared_task(name=\"q\")\ndef older(n):\n    return n\n";
    assert!(read(named, "shop/older.py", other));
    assert!(!read(computed, "shop/older.py", other));
    // A module of the workspace that stands for the library.
    assert!(!read(
        shared,
        "celery.py",
        "def shared_task(f):\n    return f\n"
    ));
    assert!(!read(signal, "src/celery/__init__.py", ""));
    let handler = ("from django.dispatch import receiver", "@receiver(saved)");
    assert!(!read(handler, "django/__init__.py", ""));
    // None of this says anything about the task.
    for source in [
        "import worker\nfrom shop.tasks import price\nworker.run([\"x\"])\n",
        "from shop.jobs import other\nother.run = fake\n",
        "from shop.tasks import price\n\n\ndef test_price(monkeypatch):\n    monkeypatch.setattr(price, \"run\", fake)\n",
        "import asyncio\nwait: asyncio.Task = start()\nassert wait.Task == 1\n",
    ] {
        assert!(read(shared, "tests/test_tasks.py", source), "{source}");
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
