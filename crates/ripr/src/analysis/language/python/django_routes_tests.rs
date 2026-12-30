#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
//! Which view a Django test client request leads to (`django_routes.rs`).

use super::owners_tests::{extract_owners, extract_tests};
use super::related_tests::{PythonRelationKind, related_test_candidates};
use super::*;
use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};

const VIEWS: &str = "def price(request, n):\n    return n\n\n\ndef index(request):\n    return 1\n\n\nclass Order(View):\n    def get(self, request, code):\n        return code\n\n    def post(self, request, code):\n        return code\n";
const URLS: &str = "from django.urls import path\nfrom shop import views\n\nurlpatterns = [\n    path(\"\", views.index, name=\"shop\"),\n    path(\"price/new/\", views.index),\n    path(\"price/<int:n>/\", views.price, name=\"price\"),\n    path(\"order/<uuid:code>/\", views.Order.as_view(), name=\"order\"),\n]\n";
const ROOT: &str = "from django.urls import include, path\n\nurlpatterns = [path(\"shop/\", include(\"shop.urls\"))]\n";
const SETTINGS: &str = "ROOT_URLCONF = \"proj.urls\"\n";

struct Project {
    files: HashMap<PathBuf, String>,
}

impl Project {
    fn new() -> Self {
        let files = [
            ("proj/settings.py", SETTINGS),
            ("proj/urls.py", ROOT),
            ("shop/urls.py", URLS),
            ("shop/views.py", VIEWS),
        ];
        Self {
            files: files
                .into_iter()
                .map(|(file, source)| (PathBuf::from(file), source.to_string()))
                .collect(),
        }
    }

    fn with(mut self, file: &str, source: &str) -> Self {
        self.files.insert(PathBuf::from(file), source.to_string());
        self
    }

    /// The views the tests of `source` request. A function among them must have
    /// the reach-only relation, and no other function may.
    fn views(&self, source: &str) -> Result<Vec<String>, String> {
        let test_file = Path::new("shop/tests/test_views.py");
        let views_file = Path::new("shop/views.py");
        let mut sources = self.files.clone();
        sources.insert(test_file.to_path_buf(), source.to_string());
        let mut tests = extract_tests(test_file, source);
        if tests.is_empty() {
            return Err(format!("no test read in:\n{source}"));
        }
        django_routes::attach_django_requests(&mut tests, &BTreeSet::from([views_file]), &sources);
        let owners = extract_owners(
            views_file,
            sources.get(views_file).ok_or("the views file is missing")?,
        );
        let mut found: Vec<String> = tests
            .iter()
            .flat_map(|test| {
                test.django_requests
                    .views
                    .iter()
                    .map(|(_, view)| view.clone())
            })
            .collect();
        // The methods of a class view have their own test below.
        for owner in &owners {
            if owner.owner_kind == Some(OwnerKind::Function) {
                let related = related_test_candidates(owner, &tests)
                    .iter()
                    .any(|candidate| {
                        candidate.relation == PythonRelationKind::DjangoViewRequest
                            && !candidate.relation.uses_oracle()
                    });
                assert_eq!(related, found.contains(&owner.qualified_name), "{source}");
            }
        }
        found.sort();
        Ok(found)
    }

    /// The views one request in a `TestCase` leads to.
    fn request(&self, request: &str) -> Result<Vec<String>, String> {
        self.views(&case("", &format!("r = {request}")))
    }
}

fn case(setup: &str, body: &str) -> String {
    format!(
        "from django.test import Client, TestCase\nfrom django.urls import reverse\n\n\nclass ViewTest(TestCase):\n    def setUp(self):\n        self.key = make()\n        {setup}\n\n    def test_view(self):\n        {body}\n        self.assertEqual(r.status_code, 200)\n"
    )
}

#[test]
fn a_literal_path_leads_to_its_view() -> Result<(), String> {
    let project = Project::new();
    for (request, view) in [
        ("self.client.get(\"/shop/price/3/\")", "price"),
        ("self.client.get(path=\"/shop/price/3/?tax=1\")", "price"),
        ("self.client.post(\"/shop/\", {\"n\": 1})", "index"),
        ("self.client.get(\"/shop/price/new/\")", "index"),
        (
            "self.client.get(\"/shop/order/2ad6b1f0-0000-4000-8000-000000000000/\")",
            "Order.get",
        ),
    ] {
        assert_eq!(project.request(request)?, [view], "{request}");
    }
    Ok(())
}

#[test]
fn a_formatted_path_leads_to_its_view() -> Result<(), String> {
    let project = Project::new();
    for (request, view) in [
        ("self.client.get(f\"/shop/price/{self.key}/\")", "price"),
        ("self.client.get(\"/shop/price/%d/\" % self.key.n)", "price"),
        (
            "self.client.post(f\"/shop/order/{self.key}/?a=b\")",
            "Order.post",
        ),
    ] {
        assert_eq!(project.request(request)?, [view], "{request}");
    }
    // A plain variable may hold `new`, which another route answers.
    let loops = case(
        "",
        "for n in ROWS:\n            r = self.client.get(f\"/shop/price/{n}/\")",
    );
    assert!(project.views(&loops)?.is_empty());
    Ok(())
}

#[test]
fn a_reversed_name_leads_to_its_view() -> Result<(), String> {
    let request = "self.client.get(reverse(\"price\", args=[3]) + \"?tax=1\")";
    assert_eq!(Project::new().request(request)?, ["price"]);
    let spaced = Project::new().with("shop/urls.py", &format!("app_name = \"shop\"\n{URLS}"));
    assert!(spaced.request(request)?.is_empty());
    assert_eq!(
        spaced.request("self.client.get(reverse(\"shop:price\", args=[3]))")?,
        ["price"]
    );
    // Two views share the name.
    let twice = Project::new().with(
        "shop/urls.py",
        &URLS.replace("name=\"shop\"", "name=\"price\""),
    );
    assert!(twice.request(request)?.is_empty());
    // Not Django's `reverse`.
    let own = case("", &format!("r = {request}")).replace(
        "from django.urls import reverse",
        "from shop.names import reverse",
    );
    assert!(Project::new().views(&own)?.is_empty());
    Ok(())
}

#[test]
fn a_url_from_set_up_leads_to_its_view() -> Result<(), String> {
    let project = Project::new();
    let request = "r = self.client.get(self.url)";
    for url in [
        "self.url = \"/shop/price/3/\"",
        "self.url = f\"/shop/price/{self.key}/\"",
        "self.url = reverse(\"price\", args=[self.key])",
    ] {
        assert_eq!(project.views(&case(url, request))?, ["price"], "{url}");
    }
    let twice = "self.url = \"/shop/price/3/\"\n        self.url = \"/shop/\"";
    assert!(project.views(&case(twice, request))?.is_empty());
    let local = case(
        "",
        "url = \"/shop/price/3/\"\n        r = self.client.get(url)",
    );
    assert_eq!(project.views(&local)?, ["price"]);
    Ok(())
}

#[test]
fn only_a_django_client_sends_requests() -> Result<(), String> {
    let project = Project::new();
    let own = case(
        "self.http = Client(enforce_csrf_checks=True)",
        "r = self.http.get(\"/shop/price/3/\")",
    );
    assert_eq!(project.views(&own)?, ["price"]);
    let other = own.replace("Client(enforce_csrf_checks=True)", "Session()");
    assert!(project.views(&other)?.is_empty());
    let replaced = case(
        "self.client = Session()",
        "r = self.client.get(\"/shop/price/3/\")",
    );
    assert!(project.views(&replaced)?.is_empty());
    let fixture =
        "def test_view(client):\n    assert client.get(\"/shop/price/3/\").status_code == 200\n";
    assert_eq!(project.views(fixture)?, ["price"]);
    let local = "from django.test import Client\n\n\ndef test_view():\n    c = Client()\n    assert c.get(\"/shop/price/3/\").status_code == 200\n";
    assert_eq!(project.views(local)?, ["price"]);
    Ok(())
}

#[test]
fn an_unread_entry_in_front_leaves_the_request_unlinked() -> Result<(), String> {
    let request = "self.client.get(\"/shop/price/3/\")";
    for urls in [
        // Outside the workspace, `re_path`, and a computed route.
        ROOT.replace("[path", "[path(\"\", include(\"allauth.urls\")), path"),
        ROOT.replace("[path", "[re_path(r\"^shop/price/\", other), path"),
        ROOT.replace("[path", "[path(PREFIX + \"x/\", other), path"),
        ROOT.replace("\"shop/\"", "PREFIX"),
        // A statement that may put an entry in front.
        format!("{ROOT}if DEBUG:\n    urlpatterns = [path(\"\", debug)] + urlpatterns\n"),
        format!("{ROOT}urlpatterns.insert(0, path(\"\", debug))\n"),
    ] {
        let project = Project::new().with("proj/urls.py", &urls);
        assert!(project.request(request)?.is_empty(), "{urls}");
    }
    for urls in [
        // Behind the route, or under another path.
        ROOT.replace(")]", "), path(\"\", include(\"allauth.urls\"))]"),
        ROOT.replace("[path", "[path(\"admin/\", admin.site.urls), path"),
        // A view that is not read answers its own route only.
        ROOT.replace("[path", "[path(\"\", outside.index), path"),
        format!("{ROOT}if DEBUG:\n    urlpatterns += [path(\"\", debug)]\n"),
        // A prefix a deployment may set.
        ROOT.replace("\"shop/\"", "f\"{prefix}shop/\"").replace(
            "urlpatterns",
            "prefix = \"\"\nif SITE:\n    prefix = SITE\n\nurlpatterns",
        ),
    ] {
        let project = Project::new().with("proj/urls.py", &urls);
        assert_eq!(project.request(request)?, ["price"], "{urls}");
    }
    Ok(())
}

#[test]
fn lists_and_wrapped_views_are_read() -> Result<(), String> {
    let request = "self.client.get(\"/shop/price/3/\")";
    let nested = "from django.urls import include, path\nfrom django.contrib.auth.decorators import login_required\nfrom shop.views import price\n\nprices = [path(\"<int:n>/\", login_required(price))]\nurlpatterns = [path(\"price/\", include(prices))]\n";
    let project = Project::new().with("shop/urls.py", nested);
    assert_eq!(project.request(request)?, ["price"]);
    // A wrapper this pass does not know may never call the view.
    let unknown = nested.replace("login_required(price)", "gate(price)");
    let project = Project::new().with("shop/urls.py", &unknown);
    assert!(project.request(request)?.is_empty());
    Ok(())
}

#[test]
fn no_url_table_or_another_one_links_nothing() -> Result<(), String> {
    let request = "self.client.get(\"/shop/price/3/\")";
    let project = Project::new().with("proj/other.py", "ROOT_URLCONF = \"proj.other_urls\"\n");
    assert!(project.request(request)?.is_empty());
    let project = Project::new().with("proj/settings.py", "ROOT_URLCONF = env(\"URLS\")\n");
    assert!(project.request(request)?.is_empty());
    let test = case("", &format!("r = {request}")).replace(
        "class ViewTest",
        "@override_settings(ROOT_URLCONF=\"proj.other\")\nclass ViewTest",
    );
    assert!(Project::new().views(&test)?.is_empty());
    for other in [
        "/price/3/",
        "/shop/price/three/",
        "/shop/price/3/more/",
        "shop/price/3/",
        "/shop/price/3",
    ] {
        let request = format!("self.client.get(\"{other}\")");
        assert!(Project::new().request(&request)?.is_empty(), "{other}");
    }
    Ok(())
}

/// How a test in a `TestCase` with this body relates to the method `owner` of
/// `views`, which `urls` routes.
fn relation(
    views: &str,
    urls: &str,
    owner: &str,
    body: &str,
) -> Result<Option<PythonRelationKind>, String> {
    // A name that is not `views`: a shared stem is a relation of its own.
    let test_file = Path::new("shop/tests/test_pages.py");
    let views_file = Path::new("shop/views.py");
    let project = Project::new()
        .with("shop/views.py", views)
        .with("shop/urls.py", urls);
    let source = case("", body);
    let mut tests = extract_tests(test_file, &source);
    let mut sources = project.files;
    sources.insert(test_file.to_path_buf(), source);
    django_routes::attach_django_requests(&mut tests, &BTreeSet::from([views_file]), &sources);
    let owners = extract_owners(views_file, views);
    let owner = owners
        .iter()
        .find(|found| found.qualified_name == owner)
        .ok_or("the method is missing")?;
    Ok(related_test_candidates(owner, &tests)
        .first()
        .map(|candidate| candidate.relation))
}

const CLASSES: &str = "from django.views import View\n\n\ndef index(request):\n    return 1\n\n\nclass Order(View):\n    def get(self, request, n):\n        return n\n\n\nclass Price(View):\n    def get(self, request, n):\n        return n + 1\n";
const ROUTED: &str = "from django.urls import path\nfrom shop import views\n\nurlpatterns = [\n    path(\"\", views.index),\n    path(\"order/<int:n>/\", views.Order.as_view()),\n    path(\"price/<int:n>/\", views.Price.as_view()),\n]\n";

#[test]
fn a_request_is_no_call_of_every_view_method_of_its_verb() -> Result<(), String> {
    let order = "r = self.client.get(\"/shop/order/3/\")";
    // The request that leads to the view, and requests that lead elsewhere:
    // another class, a function, no route.
    for (body, expected) in [
        (order, Some(PythonRelationKind::DjangoViewRequest)),
        ("r = self.client.get(\"/shop/price/3/\")", None),
        ("r = self.client.get(\"/shop/\")", None),
        ("r = self.client.get(\"/shop/none/3/\")", None),
    ] {
        assert_eq!(
            relation(CLASSES, ROUTED, "Order.get", body)?,
            expected,
            "{body}"
        );
    }
    // A call of the method itself keeps its relation, also beside a request.
    for body in [
        "r = Order().get(make(), 3)".to_string(),
        format!("{order}\n        r = Order().get(make(), 3)"),
    ] {
        assert_eq!(
            relation(CLASSES, ROUTED, "Order.get", &body)?,
            Some(PythonRelationKind::SyntacticCall),
            "{body}"
        );
    }
    Ok(())
}

#[test]
fn a_request_that_may_run_the_method_keeps_the_name_match() -> Result<(), String> {
    let price = "r = self.client.get(\"/shop/price/3/\")";
    let kept = Some(PythonRelationKind::SyntacticCall);
    for body in [
        // The URL, a redirect or an option is not known.
        "r = self.client.get(self.missing)",
        "r = self.client.get(\"/shop/price/3/\", follow=True)",
        "r = self.client.get(\"/shop/price/3/\", **OPTIONS)",
        // Another object's `get`.
        "r = self.client.get(\"/shop/price/3/\")\n        self.key.get(1)",
    ] {
        assert_eq!(
            relation(CLASSES, ROUTED, "Order.get", body)?,
            kept,
            "{body}"
        );
    }
    for views in [
        // A subclass, a base that is not known, and a view that calls a view.
        CLASSES.replace("Price(View)", "Price(Order)"),
        CLASSES.replace("Price(View)", "Price(make_base())"),
        CLASSES.replace("Price(View)", "Price(Unknown)"),
        CLASSES.replace("return n + 1", "return Order.as_view()(request, n=n)"),
        CLASSES.replace("return n + 1", "return Order().get(request, n)"),
        // Code that is no routed view, by name or by text, and a subclass.
        format!("{CLASSES}\ndef show(request):\n    return Order().get(request, 3)\n"),
        format!("{CLASSES}\nVIEWS = [import_string(\"shop.views.Order\")]\n"),
        format!("{CLASSES}\n\nclass Late(Order):\n    pass\n\n\nVIEWS = [Late]\n"),
    ] {
        assert_eq!(
            relation(&views, ROUTED, "Order.get", price)?,
            kept,
            "{views}"
        );
    }
    // An entry that is not read may lead to the view.
    let unread = ROUTED.replace(
        "urlpatterns = [",
        "urlpatterns = [\n    re_path(\"^p\", other),",
    );
    assert_eq!(relation(CLASSES, &unread, "Order.get", price)?, kept);
    let handler = format!("{ROUTED}handler404 = views.Order.as_view()\n");
    assert_eq!(relation(CLASSES, &handler, "Order.get", price)?, kept);
    // Reading the request and calling the base are no other view.
    let plain = CLASSES.replace(
        "return n + 1",
        "return super().get(request, n) + request.GET.get(\"tax\")",
    );
    assert_eq!(relation(&plain, ROUTED, "Order.get", price)?, None);
    // Nor is a subclass that nothing uses, or `super(...)`.
    let subclass = format!(
        "{CLASSES}\n\nclass Late(Order):\n    def get(self, request, n):\n        return super(Late, self).get(request, n)\n"
    );
    assert_eq!(relation(&subclass, ROUTED, "Order.get", price)?, None);
    Ok(())
}
