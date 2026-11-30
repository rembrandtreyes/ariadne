//! PHP call resolution: namespaces, `use` imports, `$this`, `self::`,
//! `static::`, `parent::`, typed properties and parameters, `new`, return
//! types and traits.

mod common;

use common::{assert_target, assert_unlinked, call, index};

#[test]
fn php_names_resolve_through_the_namespace_and_use_imports() {
    let calls = index(&[
        (
            "src/Util/Helper.php",
            "<?php\n\
             namespace App\\Util;\n\
             class Helper {\n\
             \x20   public static function make(): Helper { return new Helper(); }\n\
             \x20   public function run(): void {}\n\
             }\n",
        ),
        (
            "src/Other/Helper.php",
            "<?php\n\
             namespace App\\Other;\n\
             class Helper {\n\
             \x20   public static function make(): void {}\n\
             }\n",
        ),
        (
            "src/Main.php",
            "<?php\n\
             namespace App;\n\
             use App\\Util\\Helper;\n\
             use App\\Other\\Helper as OtherHelper;\n\
             class Main {\n\
             \x20   public function go(): void {\n\
             \x20       Helper::make();\n\
             \x20       OtherHelper::make();\n\
             \x20       new Helper();\n\
             \x20       Helper::make()->run();\n\
             \x20   }\n\
             }\n",
        ),
    ]);
    assert_target(
        &calls,
        "src/Main.php",
        7,
        "Helper::make",
        "src/Util/Helper.php:App\\Util\\Helper::make",
    );
    assert_target(
        &calls,
        "src/Main.php",
        8,
        "OtherHelper::make",
        "src/Other/Helper.php:App\\Other\\Helper::make",
    );
    assert_target(
        &calls,
        "src/Main.php",
        9,
        "Helper",
        "src/Util/Helper.php:App\\Util\\Helper",
    );
    // A declared return type gives the type of the result.
    assert_target(
        &calls,
        "src/Main.php",
        10,
        "Helper::make()->run",
        "src/Util/Helper.php:App\\Util\\Helper::run",
    );
}

#[test]
fn php_this_self_static_and_parent_name_the_enclosing_classes() {
    let calls = index(&[(
        "src/Shapes.php",
        "<?php\n\
         namespace S;\n\
         class Base {\n\
         \x20   public function __construct(int $x) {}\n\
         \x20   public function shared(): void {}\n\
         \x20   public static function create(): static { return new static(1); }\n\
         }\n\
         class Kid extends Base {\n\
         \x20   public function __construct() { parent::__construct(1); }\n\
         \x20   public function own(): void {}\n\
         \x20   public function work(): void {\n\
         \x20       $this->shared();\n\
         \x20       $this->own();\n\
         \x20       self::create();\n\
         \x20       static::create()->own();\n\
         \x20   }\n\
         }\n",
    )]);
    assert_target(
        &calls,
        "src/Shapes.php",
        9,
        "parent::__construct",
        "src/Shapes.php:S\\Base::__construct",
    );
    assert_target(
        &calls,
        "src/Shapes.php",
        12,
        "$this->shared",
        "src/Shapes.php:S\\Base::shared",
    );
    assert_target(
        &calls,
        "src/Shapes.php",
        13,
        "$this->own",
        "src/Shapes.php:S\\Kid::own",
    );
    assert_target(
        &calls,
        "src/Shapes.php",
        14,
        "self::create",
        "src/Shapes.php:S\\Base::create",
    );
    // `static` as a return type is the class the call was made on.
    assert_target(
        &calls,
        "src/Shapes.php",
        15,
        "static::create()->own",
        "src/Shapes.php:S\\Kid::own",
    );
}

#[test]
fn php_typed_properties_parameters_and_locals_give_receivers() {
    let calls = index(&[(
        "src/Logger.php",
        "<?php\n\
         namespace L;\n\
         interface Formatter { public function format(string $s): string; }\n\
         class LineFormatter implements Formatter {\n\
         \x20   public function format(string $s): string { return $s; }\n\
         }\n\
         class Logger {\n\
         \x20   private Formatter $formatter;\n\
         \x20   /** @var LineFormatter */\n\
         \x20   protected $line;\n\
         \x20   public function __construct(private LineFormatter $promoted) {}\n\
         \x20   public function log(Formatter $f, $untyped): void {\n\
         \x20       $this->formatter->format('a');\n\
         \x20       $this->line->format('b');\n\
         \x20       $this->promoted->format('c');\n\
         \x20       $f->format('d');\n\
         \x20       $x = new LineFormatter();\n\
         \x20       $x->format('e');\n\
         \x20       $untyped->format('f');\n\
         \x20   }\n\
         }\n",
    )]);
    // A call through an interface is a call of the method it declares.
    assert_target(
        &calls,
        "src/Logger.php",
        13,
        "$this->formatter->format",
        "src/Logger.php:L\\Formatter::format",
    );
    assert_target(
        &calls,
        "src/Logger.php",
        14,
        "$this->line->format",
        "src/Logger.php:L\\LineFormatter::format",
    );
    assert_target(
        &calls,
        "src/Logger.php",
        15,
        "$this->promoted->format",
        "src/Logger.php:L\\LineFormatter::format",
    );
    assert_target(
        &calls,
        "src/Logger.php",
        16,
        "$f->format",
        "src/Logger.php:L\\Formatter::format",
    );
    assert_target(
        &calls,
        "src/Logger.php",
        18,
        "$x->format",
        "src/Logger.php:L\\LineFormatter::format",
    );
    assert_unlinked(&calls, "src/Logger.php", 19, "$untyped->format", "unknown");
}

#[test]
fn php_trait_methods_come_before_the_parents() {
    let calls = index(&[(
        "src/T.php",
        "<?php\n\
         trait Greets { public function hello(): void {} }\n\
         class P { public function hello(): void {} public function bye(): void {} }\n\
         class C extends P {\n\
         \x20   use Greets;\n\
         \x20   public function go(): void { $this->hello(); $this->bye(); }\n\
         }\n",
    )]);
    let hello = call(&calls, "src/T.php", 6, "$this->hello");
    assert_eq!(
        hello.target.as_deref(),
        Some("src/T.php:Greets::hello"),
        "{hello:?}"
    );
    let bye = call(&calls, "src/T.php", 6, "$this->bye");
    assert_eq!(bye.target.as_deref(), Some("src/T.php:P::bye"), "{bye:?}");
}

#[test]
fn php_calls_inside_arguments_and_closures_are_recorded() {
    let calls = index(&[(
        "src/A.php",
        "<?php\n\
         class A {\n\
         \x20   public function a(): int { return 1; }\n\
         \x20   public function b(int $x): int { return $x; }\n\
         \x20   public function go(): void {\n\
         \x20       $this->b($this->a());\n\
         \x20       $f = fn() => $this->a();\n\
         \x20       $g = function () { return $this->a(); };\n\
         \x20   }\n\
         }\n",
    )]);
    assert_target(&calls, "src/A.php", 6, "$this->a", "src/A.php:A::a");
    assert_target(&calls, "src/A.php", 7, "$this->a", "src/A.php:A::a");
    assert_target(&calls, "src/A.php", 8, "$this->a", "src/A.php:A::a");
}

#[test]
fn php_namespaced_function_that_may_shadow_a_global_one_is_ambiguous() {
    let calls = index(&[
        (
            "src/Mailer.php",
            "<?php\n\
             namespace App;\n\
             function helper(): void {}\n\
             class Mailer {\n\
             \x20   public function send(): void {\n\
             \x20       mail('a', 'b', 'c');\n\
             \x20       helper();\n\
             \x20       strlen('x');\n\
             \x20   }\n\
             }\n",
        ),
        (
            "tests/MailerTest.php",
            "<?php\n\
             namespace App;\n\
             function mail($to, $subject, $body) { return true; }\n",
        ),
    ]);
    // The test's `App\\mail` runs only where its file has been loaded;
    // elsewhere PHP's own `mail` does.
    assert_unlinked(&calls, "src/Mailer.php", 6, "mail", "ambiguous");
    assert_target(
        &calls,
        "src/Mailer.php",
        7,
        "helper",
        "src/Mailer.php:App\\helper",
    );
    assert_unlinked(&calls, "src/Mailer.php", 8, "strlen", "builtin");
}

#[test]
fn php_intersection_type_reaches_the_repository_type_it_names() {
    let calls = index(&[(
        "tests/HandlerTest.php",
        "<?php\n\
         class Handler { public function handle(): void {} }\n\
         class HandlerTest {\n\
         \x20   private Handler&\\PHPUnit\\MockObject $handler;\n\
         \x20   public function test(): void { $this->handler->handle(); }\n\
         }\n",
    )]);
    assert_target(
        &calls,
        "tests/HandlerTest.php",
        5,
        "$this->handler->handle",
        "tests/HandlerTest.php:Handler::handle",
    );
}

#[test]
fn php_doc_comment_methods_and_anonymous_classes_are_definitions() {
    let calls = index(&[(
        "src/TestHandler.php",
        "<?php\n\
         /**\n\
         \x20* @method bool hasErrorRecords()\n\
         \x20*/\n\
         class TestHandler {\n\
         \x20   public function __call($name, $args) {}\n\
         }\n\
         class Uses {\n\
         \x20   private TestHandler $handler;\n\
         \x20   public function check(): void {\n\
         \x20       $this->handler->hasErrorRecords();\n\
         \x20       $anon = new class {\n\
         \x20           public function a(): void { $this->b(); }\n\
         \x20           public function b(): void {}\n\
         \x20       };\n\
         \x20   }\n\
         }\n",
    )]);
    assert_target(
        &calls,
        "src/TestHandler.php",
        11,
        "$this->handler->hasErrorRecords",
        "src/TestHandler.php:TestHandler::hasErrorRecords",
    );
    let inner = call(&calls, "src/TestHandler.php", 13, "$this->b");
    assert_eq!(inner.caller, "class@anonymous@12:20::a", "{inner:?}");
    assert_eq!(
        inner.target.as_deref(),
        Some("src/TestHandler.php:class@anonymous@12:20::b"),
        "{inner:?}"
    );
}
