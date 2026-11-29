//! TypeScript and JavaScript call resolution: links rest on scope, imports
//! and receiver types.

mod common;

use common::{assert_target, assert_unlinked, call, index};

#[test]
fn calls_inside_class_methods_are_recorded_and_resolved() {
    // Method bodies used to be skipped entirely.
    let calls = index(&[(
        "src/svc.ts",
        "export class Db {\n\
         \x20 query(): Row { return new Row() }\n\
         }\n\
         export class Row {\n\
         \x20 id(): number { return 1 }\n\
         }\n\
         export class App {\n\
         \x20 private cache = new Db()\n\
         \x20 constructor(private db: Db) {}\n\
         \x20 run(): number { return this.step() }\n\
         \x20 step(): number { return this.db.query().id() + this.cache.query().id() }\n\
         }\n",
    )]);
    assert_target(&calls, "src/svc.ts", 10, "this.step", "src/svc.ts:App.step");
    for c in calls
        .iter()
        .filter(|c| c.line == 11 && c.name.ends_with("query"))
    {
        assert_eq!(c.target.as_deref(), Some("src/svc.ts:Db.query"), "{c:?}");
    }
    for c in calls
        .iter()
        .filter(|c| c.line == 11 && c.name.ends_with("id"))
    {
        assert_eq!(c.target.as_deref(), Some("src/svc.ts:Row.id"), "{c:?}");
    }
}

#[test]
fn method_on_an_untyped_value_is_not_linked_by_name() {
    let calls = index(&[(
        "src/svc.ts",
        "export class Store {\n\
         \x20 get(key: string) { return key }\n\
         }\n\
         export function read(client: any, other) {\n\
         \x20 other.get('x')\n\
         \x20 return client.get('/')\n\
         }\n",
    )]);
    assert_unlinked(&calls, "src/svc.ts", 5, "other.get", "unknown");
    assert_unlinked(&calls, "src/svc.ts", 6, "client.get", "external");
}

#[test]
fn imports_reexports_and_namespaces() {
    let calls = index(&[
        (
            "src/core.ts",
            "export function make() { return 1 }\nexport default function boot() {}\n",
        ),
        (
            "src/index.ts",
            "export { make as build } from './core'\nexport * from './tools'\n",
        ),
        ("src/tools.ts", "export const tidy = () => {}\n"),
        (
            "src/app.ts",
            "import boot, { make } from './core'\n\
             import { build, tidy } from './index'\n\
             import * as core from './core'\n\
             export function run() {\n\
             \x20 boot()\n\
             \x20 make()\n\
             \x20 build()\n\
             \x20 tidy()\n\
             \x20 core.make()\n\
             }\n",
        ),
    ]);
    assert_target(&calls, "src/app.ts", 5, "boot", "src/core.ts:boot");
    assert_target(&calls, "src/app.ts", 6, "make", "src/core.ts:make");
    assert_target(&calls, "src/app.ts", 7, "build", "src/core.ts:make");
    assert_target(&calls, "src/app.ts", 8, "tidy", "src/tools.ts:tidy");
    assert_target(&calls, "src/app.ts", 9, "core.make", "src/core.ts:make");
}

#[test]
fn interface_typed_receiver_links_to_the_interface_method() {
    let calls = index(&[(
        "src/router.ts",
        "export interface Router {\n\
         \x20 match(path: string): boolean\n\
         }\n\
         export class TrieRouter implements Router {\n\
         \x20 match(path: string): boolean { return path.length > 0 }\n\
         }\n\
         export function viaInterface(r: Router) { return r.match('/') }\n\
         export function viaClass(r: TrieRouter) { return r.match('/') }\n",
    )]);
    assert_target(
        &calls,
        "src/router.ts",
        7,
        "r.match",
        "src/router.ts:Router.match",
    );
    assert_target(
        &calls,
        "src/router.ts",
        8,
        "r.match",
        "src/router.ts:TrieRouter.match",
    );
}

#[test]
fn field_holding_a_function_hides_the_interface_method() {
    // `match = matcher` is a property; calling it names the property, not
    // the interface's method.
    let calls = index(&[(
        "src/router.ts",
        "const matcher = (path: string) => path.length > 0\n\
         export interface Router {\n\
         \x20 match(path: string): boolean\n\
         }\n\
         export class FastRouter implements Router {\n\
         \x20 match: typeof matcher = matcher\n\
         }\n\
         export function use(r: FastRouter) { return r.match('/') }\n",
    )]);
    assert_unlinked(&calls, "src/router.ts", 8, "r.match", "local");
}

#[test]
fn constructor_calls_link_to_the_constructor_or_the_class() {
    let calls = index(&[(
        "src/nodes.ts",
        "export class Node {\n\
         \x20 constructor(public tag: string) {}\n\
         }\n\
         export class Fragment extends Node {}\n\
         export function make() {\n\
         \x20 const a = new Node('p')\n\
         \x20 const b = new Fragment('f')\n\
         \x20 return [a, b]\n\
         }\n",
    )]);
    assert_target(
        &calls,
        "src/nodes.ts",
        6,
        "Node",
        "src/nodes.ts:Node.constructor",
    );
    // `Fragment` declares no constructor: the call names the class.
    assert_target(
        &calls,
        "src/nodes.ts",
        7,
        "Fragment",
        "src/nodes.ts:Fragment",
    );
}

#[test]
fn callback_parameters_take_types_from_the_declared_function_type() {
    let calls = index(&[(
        "src/mw.ts",
        "export class Context {\n\
         \x20 header(name: string) { return name }\n\
         }\n\
         type Next = () => Promise<void>\n\
         type Middleware = (c: Context, next: Next) => Promise<void>\n\
         export const cors = (): Middleware => {\n\
         \x20 return async function inner(c, next) {\n\
         \x20   c.header('origin')\n\
         \x20   await next()\n\
         \x20 }\n\
         }\n\
         export function each(items: Context[]) {\n\
         \x20 items.forEach((item) => item.header('x'))\n\
         }\n",
    )]);
    assert_target(
        &calls,
        "src/mw.ts",
        8,
        "c.header",
        "src/mw.ts:Context.header",
    );
    assert_target(
        &calls,
        "src/mw.ts",
        13,
        "item.header",
        "src/mw.ts:Context.header",
    );
    assert_unlinked(&calls, "src/mw.ts", 9, "next", "local");
}

#[test]
fn generic_return_type_is_not_assumed_to_be_its_constraint() {
    // `clone<T extends Node>(x: T): T` returns whatever it was given.
    let calls = index(&[(
        "src/jsx.ts",
        "export class Node {\n\
         \x20 render(): string { return '' }\n\
         }\n\
         export function clone<T extends Node | string>(value: T): T { return value }\n\
         export function use(text: string) {\n\
         \x20 return clone(text).render()\n\
         }\n",
    )]);
    let render = call(&calls, "src/jsx.ts", 6, "clone(text).render");
    assert_eq!(render.target, None, "{render:?}");
}

#[test]
fn instanceof_narrows_the_receiver() {
    let calls = index(&[(
        "src/err.ts",
        "export class HttpError extends Error {\n\
         \x20 response(): string { return '' }\n\
         }\n\
         export function handle(ctx: { error: Error }) {\n\
         \x20 if (ctx.error instanceof HttpError) {\n\
         \x20   return ctx.error.response()\n\
         \x20 }\n\
         \x20 return ''\n\
         }\n",
    )]);
    assert_target(
        &calls,
        "src/err.ts",
        6,
        "ctx.error.response",
        "src/err.ts:HttpError.response",
    );
}

#[test]
fn javascript_classes_and_requires() {
    let calls = index(&[
        (
            "lib/util.js",
            "function tidy() {}\nmodule.exports = { tidy }\n",
        ),
        (
            "lib/app.js",
            "const util = require('./util')\n\
             class App {\n\
             \x20 start() { this.stop() }\n\
             \x20 stop() {}\n\
             }\n\
             function main() { new App().start() }\n",
        ),
    ]);
    assert_target(&calls, "lib/app.js", 3, "this.stop", "lib/app.js:App.stop");
    assert_target(
        &calls,
        "lib/app.js",
        6,
        "newApp().start",
        "lib/app.js:App.start",
    );
    let _ = &calls;
}
