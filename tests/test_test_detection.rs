//! Test detection in every language, and tests linked to the code they call.
//!
//! The Rust and C# parsers mark tests themselves (`#[test]`, `mod tests`,
//! `[Fact]`). Every language also relies on the file's path, so a symbol in `tests/`,
//! `spec/`, `__tests__/`, `test_*.py`, `*_test.go`, `*.spec.ts` or a .NET
//! `*.Tests/` project must come out of indexing with `is_test = 1`. Everything
//! that answers "which tests cover this?" reads that flag.

use std::borrow::Cow;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use ariadne::analysis::affected_tests::find_affected_tests_for_files;
use ariadne::dashboard::api::{propose_edit_plan, ApiQuery, DbState, ProposeEditPlanQuery};
use ariadne::db::Database;
use ariadne::mcp::tools::AriadneService;
use axum::extract::State;
use rmcp::model::*;
use rmcp::service::{AtomicU32RequestIdProvider, Peer, RequestContext, RoleServer};
use rmcp::ServerHandler;
use rusqlite::params;

fn put(root: &Path, rel: &str, body: &str) {
    let path = root.join(rel);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, body).unwrap();
}

/// Index a small repository with production code and tests in Python,
/// TypeScript, Go, Ruby and C#, plus a fixture that looks like a test.
///
/// The checkout itself lives under a directory called `tests`, so a rule that
/// looked at absolute paths would wrongly mark everything as a test.
fn index_polyglot() -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::Builder::new()
        .prefix("ariadne-poly")
        .tempdir()
        .unwrap();
    let root = dir.path().join("tests").join("checkout");

    // Python: tests/test_*.py, and a second test with the same name elsewhere.
    put(
        &root,
        "src/app.py",
        "def greet(name):\n    return 'hi ' + name\n",
    );
    put(
        &root,
        "tests/test_app.py",
        "from src.app import greet\n\ndef test_greet():\n    assert greet('a') == 'hi a'\n",
    );
    put(
        &root,
        "tests/unit/test_app_again.py",
        "from src.app import greet\n\ndef test_greet():\n    assert greet('b') == 'hi b'\n",
    );
    // TypeScript: a named function in *.spec.ts, and describe/it in __tests__/.
    put(
        &root,
        "web/src/math.ts",
        "export function add(a: number, b: number): number {\n  return a + b;\n}\n",
    );
    put(
        &root,
        "web/src/math.spec.ts",
        "import { add } from './math';\n\nexport function checksAdd(): void {\n  if (add(1, 2) !== 3) throw new Error('bad');\n}\n",
    );
    put(
        &root,
        "web/src/__tests__/add.test.ts",
        "import { add } from '../math';\n\ndescribe('add', () => {\n  it('adds', () => {\n    add(2, 2);\n  });\n});\n",
    );
    // Go: *_test.go in the same package.
    put(
        &root,
        "pkg/calc/calc.go",
        "package calc\n\nfunc Double(n int) int {\n\treturn n * 2\n}\n",
    );
    put(
        &root,
        "pkg/calc/calc_test.go",
        "package calc\n\nimport \"testing\"\n\nfunc TestDouble(t *testing.T) {\n\tif Double(2) != 4 {\n\t\tt.Fatal(\"bad\")\n\t}\n}\n",
    );
    // Ruby: RSpec describe/it blocks (top-level code) in spec/, reaching the
    // code through `require_relative`, a load-path `require`, a `let` and
    // `described_class`. `Order#total` shares a name with `Cart#total`.
    put(&root, "lib/shout.rb", "def shout(s)\n  s.upcase\nend\n");
    put(
        &root,
        "lib/shop/cart.rb",
        "module Shop\n  class Cart\n    def initialize\n      @items = []\n    end\n\n    def total\n      @items.size\n    end\n  end\nend\n",
    );
    put(
        &root,
        "lib/shop/order.rb",
        "module Shop\n  class Order\n    def total\n      9\n    end\n  end\nend\n",
    );
    put(
        &root,
        "spec/shout_spec.rb",
        "require_relative '../lib/shout'\n\nRSpec.describe 'shout' do\n  it 'upcases' do\n    expect(shout('a')).to eq('A')\n  end\nend\n",
    );
    put(
        &root,
        "spec/shop/cart_spec.rb",
        "require 'shop/cart'\n\nRSpec.describe Shop::Cart do\n  let(:cart) { described_class.new }\n\n  it 'starts empty' do\n    expect(cart.total).to eq(0)\n  end\nend\n",
    );
    // C#: an xUnit project at the repository root, calling through a local,
    // a field and a chained `new`. `Order.Total` shares a name with
    // `Cart.Total`.
    put(
        &root,
        "Shop/Cart.cs",
        "namespace Shop {\n  public class Cart {\n    public int Total() { return 3; }\n  }\n}\n",
    );
    put(
        &root,
        "Shop/Order.cs",
        "namespace Shop {\n  public class Order {\n    public int Total() { return 9; }\n  }\n}\n",
    );
    put(
        &root,
        "Shop.Tests/CartTests.cs",
        "using Shop;\nusing Xunit;\n\nnamespace Shop.Tests {\n  public class CartTests {\n    private readonly Cart _cart = new Cart();\n\n    [Fact]\n    public void TotalIsThree() {\n      var cart = new Cart();\n      Assert.Equal(3, cart.Total());\n    }\n\n    [Fact]\n    public void FieldTotal() { Assert.Equal(3, _cart.Total()); }\n\n    [Fact]\n    public void ChainedTotal() { Assert.Equal(3, new Shop.Cart().Total()); }\n  }\n}\n",
    );
    // A fixture: sample input that happens to be named like a test.
    put(
        &root,
        "tests/fixtures/sample/test_sample.py",
        "from src.app import greet\n\ndef test_sample():\n    greet('x')\n",
    );

    let db_path = dir.path().join("index.db");
    let db = Database::open(&db_path).unwrap();
    ariadne::pipeline::run_full_pipeline(&db, &root, &ariadne::config::RepoConfig::default())
        .unwrap();
    (dir, db_path)
}

/// `(is_test, is_dead)` of the symbol `name` in the file at `path`.
fn flags(db: &Database, path: &str, name: &str) -> (bool, bool) {
    db.conn()
        .query_row(
            "SELECT s.is_test, s.is_dead FROM symbols s JOIN files f ON f.id = s.file_id
             WHERE f.path = ?1 AND s.name = ?2",
            params![path, name],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap_or_else(|e| panic!("{path} :: {name}: {e}"))
}

#[test]
fn symbols_in_test_files_are_tests_in_every_language() {
    let (_dir, db_path) = index_polyglot();
    let db = Database::open(&db_path).unwrap();

    for (path, name) in [
        ("tests/test_app.py", "test_greet"),
        ("tests/unit/test_app_again.py", "test_greet"),
        ("web/src/math.spec.ts", "checksAdd"),
        ("web/src/__tests__/add.test.ts", "<module>"),
        ("pkg/calc/calc_test.go", "TestDouble"),
        ("spec/shout_spec.rb", "<module>"),
        ("Shop.Tests/CartTests.cs", "CartTests"),
        ("Shop.Tests/CartTests.cs", "TotalIsThree"),
    ] {
        let (is_test, is_dead) = flags(&db, path, name);
        assert!(is_test, "{path} :: {name} should be a test");
        assert!(!is_dead, "{path} :: {name} is a test, not dead code");
    }
    for (path, name) in [
        ("src/app.py", "greet"),
        ("web/src/math.ts", "add"),
        ("pkg/calc/calc.go", "Double"),
        ("lib/shout.rb", "shout"),
        ("Shop/Cart.cs", "Total"),
        // Sample input, not a test, even inside tests/.
        ("tests/fixtures/sample/test_sample.py", "test_sample"),
    ] {
        assert!(!flags(&db, path, name).0, "{path} :: {name} is not a test");
    }
}

#[test]
fn affected_tests_finds_tests_in_every_language() {
    let (_dir, db_path) = index_polyglot();
    let db = Database::open(&db_path).unwrap();

    let py = find_affected_tests_for_files(&db, &["src/app.py".to_string()]).unwrap();
    assert_eq!(py.test_functions, ["test_greet", "test_greet"]);
    assert_eq!(
        py.test_files,
        ["tests/test_app.py", "tests/unit/test_app_again.py"],
        "the fixture is not a test to run"
    );

    let ts = find_affected_tests_for_files(&db, &["web/src/math.ts".to_string()]).unwrap();
    let mut names = ts.test_functions.clone();
    names.sort();
    // describe/it blocks are top-level code, reported by their file.
    assert_eq!(names, ["checksAdd", "web/src/__tests__/add.test.ts"]);
    assert_eq!(
        ts.test_files,
        ["web/src/__tests__/add.test.ts", "web/src/math.spec.ts"]
    );

    let go = find_affected_tests_for_files(&db, &["pkg/calc/calc.go".to_string()]).unwrap();
    assert_eq!(go.test_functions, ["TestDouble"]);
}

/// The names of the tests reaching `path`, sorted.
fn affected(db: &Database, path: &str) -> Vec<String> {
    let mut names = find_affected_tests_for_files(db, &[path.to_string()])
        .unwrap()
        .test_functions;
    names.sort();
    names
}

#[test]
fn csharp_tests_reach_the_methods_they_call_on_typed_receivers() {
    let (_dir, db_path) = index_polyglot();
    let db = Database::open(&db_path).unwrap();

    // `cart.Total()` on a local, `_cart.Total()` on a field and
    // `new Shop.Cart().Total()` all reach `Cart.Total`. The test class itself
    // is listed because its field initializer constructs a Cart.
    assert_eq!(
        affected(&db, "Shop/Cart.cs"),
        ["CartTests", "ChainedTotal", "FieldTotal", "TotalIsThree"]
    );
    // `Order.Total` has the same name but no test calls it.
    assert!(affected(&db, "Shop/Order.cs").is_empty());
}

#[test]
fn ruby_specs_reach_the_code_they_require_and_call() {
    let (_dir, db_path) = index_polyglot();
    let db = Database::open(&db_path).unwrap();

    // `require_relative '../lib/shout'`, then `shout('a')` inside `it`.
    assert_eq!(affected(&db, "lib/shout.rb"), ["spec/shout_spec.rb"]);
    // `require 'shop/cart'` from the load path, then `cart.total` where
    // `let(:cart) { described_class.new }`.
    assert_eq!(
        affected(&db, "lib/shop/cart.rb"),
        ["spec/shop/cart_spec.rb"]
    );
    // `Order#total` has the same name but no spec calls it.
    assert!(affected(&db, "lib/shop/order.rb").is_empty());
}

#[tokio::test]
async fn edit_plan_counts_tests_in_every_language() {
    let (_dir, db_path) = index_polyglot();
    let state: DbState = Arc::new(db_path);
    let plan = |symbol: &str| {
        propose_edit_plan(
            State(state.clone()),
            ApiQuery(ProposeEditPlanQuery {
                symbol: Some(symbol.to_string()),
                id: None,
            }),
        )
    };
    for (symbol, tests) in [("greet", 2), ("add", 2), ("Double", 1), ("shout", 1)] {
        let p = plan(symbol).await.unwrap().0;
        assert_eq!(p.affected_test_count, tests, "tests reaching {symbol}");
    }
}

fn context() -> RequestContext<RoleServer> {
    let provider = Arc::new(AtomicU32RequestIdProvider::default());
    let (peer, _rx) = Peer::<RoleServer>::new(provider, ClientInfo::default());
    RequestContext {
        ct: tokio_util::sync::CancellationToken::new(),
        id: RequestId::Number(1),
        peer,
    }
}

async fn call(service: &AriadneService, tool: &str, changed: &str) -> serde_json::Value {
    let mut args = serde_json::Map::new();
    args.insert("changed_files".to_string(), serde_json::json!(changed));
    let req = CallToolRequestParam {
        name: Cow::Owned(tool.to_string()),
        arguments: Some(args),
    };
    let result = service.call_tool(req, context()).await.unwrap();
    assert_ne!(result.is_error, Some(true), "{tool} failed: {result:?}");
    let text = result
        .content
        .iter()
        .find_map(|c| c.as_text().map(|t| t.text.clone()))
        .unwrap();
    serde_json::from_str(&text).unwrap()
}

/// `(name, file)` of each test in a tool response, sorted.
fn tests_in(v: &serde_json::Value) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = v["affected_tests"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| {
            (
                t["name"].as_str().unwrap().to_string(),
                t["file"].as_str().unwrap().to_string(),
            )
        })
        .collect();
    out.sort();
    out
}

#[tokio::test]
async fn mcp_tools_report_each_test_once_even_when_names_repeat() {
    let (_dir, db_path) = index_polyglot();
    let service = AriadneService::new(Database::open(&db_path).unwrap());

    // Two Python tests share the name `test_greet`; both must be listed.
    let py = call(&service, "affected_tests", "src/app.py").await;
    assert_eq!(
        tests_in(&py),
        [
            ("test_greet".into(), "tests/test_app.py".into()),
            ("test_greet".into(), "tests/unit/test_app_again.py".into()),
        ]
    );
    assert_eq!(py["count"], 2);

    let ts = call(&service, "affected_tests", "web/src/math.ts").await;
    assert_eq!(
        tests_in(&ts),
        [
            ("<module>".into(), "web/src/__tests__/add.test.ts".into()),
            ("checksAdd".into(), "web/src/math.spec.ts".into()),
        ]
    );

    let diff = call(&service, "diff_impact", "src/app.py,pkg/calc/calc.go").await;
    assert_eq!(
        tests_in(&diff),
        [
            ("TestDouble".into(), "pkg/calc/calc_test.go".into()),
            ("test_greet".into(), "tests/test_app.py".into()),
            ("test_greet".into(), "tests/unit/test_app_again.py".into()),
        ]
    );

    // Two RSpec files: each file's top-level `<module>` is its own test.
    let rb = call(&service, "affected_tests", "lib/shout.rb,lib/shop/cart.rb").await;
    assert_eq!(
        tests_in(&rb),
        [
            ("<module>".into(), "spec/shop/cart_spec.rb".into()),
            ("<module>".into(), "spec/shout_spec.rb".into()),
        ]
    );
}
