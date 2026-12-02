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

#[test]
fn js_extension_in_an_import_names_the_typescript_source() {
    // ESM TypeScript writes `./core.js` for `core.ts`. Unresolved, every
    // call through such an import was labelled external.
    let calls = index(&[
        ("source/core.ts", "export function make() { return 1 }\n"),
        ("source/view.tsx", "export const view = () => null\n"),
        (
            "source/app.ts",
            "import { make } from './core.js'\n\
             import { view } from './view.js'\n\
             export function run() {\n\
             \x20 make()\n\
             \x20 view()\n\
             }\n",
        ),
    ]);
    assert_target(&calls, "source/app.ts", 4, "make", "source/core.ts:make");
    assert_target(&calls, "source/app.ts", 5, "view", "source/view.tsx:view");
}

#[test]
fn a_bare_call_never_binds_to_an_object_literal_method() {
    // Inside `{ get() { has(x) }, has() {} }` the call is to the imported
    // `has`; a sibling method is only reachable as `this.has`.
    let calls = index(&[
        (
            "src/common.ts",
            "export function has(thing: any, prop: string): boolean {\n\
             \x20 return prop in thing\n\
             }\n",
        ),
        (
            "src/proxy.ts",
            "import { has } from './common'\n\
             export const traps = {\n\
             \x20 get(state: any, prop: string) {\n\
             \x20   if (!has(state, prop)) {\n\
             \x20     return undefined\n\
             \x20   }\n\
             \x20   return state[prop]\n\
             \x20 },\n\
             \x20 has(state: any, prop: string) {\n\
             \x20   return prop in state\n\
             \x20 },\n\
             }\n",
        ),
    ]);
    assert_target(&calls, "src/proxy.ts", 4, "has", "src/common.ts:has");
}

#[test]
fn a_value_reference_is_not_linked_to_another_functions_local() {
    // `let current = base` reads the parameter `base`. It was linked to a
    // local variable of the same name declared in a different function.
    let calls = index(&[(
        "src/patches.ts",
        "export function apply(draft: any) {\n\
         \x20 let base: any = draft\n\
         \x20 return base\n\
         }\n\
         function resolvePath(base: any) {\n\
         \x20 let current = base\n\
         \x20 return current\n\
         }\n",
    )]);
    let linked: Vec<_> = calls
        .iter()
        .filter(|c| c.file == "src/patches.ts" && c.name == "base" && c.target.is_some())
        .collect();
    assert!(linked.is_empty(), "`base` must not be linked: {linked:?}");
}

#[test]
fn a_call_in_a_default_parameter_belongs_to_the_function() {
    // `(x, type = kind(x)) => …` evaluates `kind(x)` when the function is
    // called, so the function is the caller.
    let calls = index(&[(
        "src/common.ts",
        "export function kind(thing: any): number {\n\
         \x20 return 1\n\
         }\n\
         export let has = (thing: any, type = kind(thing)): boolean => type === 1\n\
         export function get(thing: any, type = kind(thing)) {\n\
         \x20 return type\n\
         }\n",
    )]);
    assert_eq!(call(&calls, "src/common.ts", 4, "kind").caller, "has");
    assert_eq!(call(&calls, "src/common.ts", 5, "kind").caller, "get");
    assert_target(&calls, "src/common.ts", 4, "kind", "src/common.ts:kind");
}

#[test]
fn a_static_method_is_inherited_through_classes_exported_by_name() {
    // `export default Model;` exports the class as a value: as a base class
    // it is still the class, so a subclass inherits its static methods,
    // whatever the class itself extends outside the repository.
    let calls = index(&[
        (
            "src/models/base/Model.ts",
            "import { Model as SequelizeModel } from \"sequelize-typescript\";\n\
             class Model<T extends object = any> extends SequelizeModel<T> {\n\
             \x20 static findOrCreateWithCtx(ctx: unknown) { return ctx }\n\
             }\n\
             export default Model;\n",
        ),
        (
            "src/models/base/IdModel.ts",
            "import Model from \"./Model\";\n\
             class IdModel<T extends object = any> extends Model<T> {}\n\
             export default IdModel;\n",
        ),
        (
            "src/models/Pin.ts",
            "import IdModel from \"./base/IdModel\";\n\
             class Pin extends IdModel<{ id: string }> {}\n\
             export default Pin;\n",
        ),
        (
            "src/commands/pinCreator.ts",
            "import Pin from \"../models/Pin\";\n\
             export function pinCreator(ctx: unknown) {\n\
             \x20 return Pin.findOrCreateWithCtx(ctx)\n\
             }\n",
        ),
    ]);
    assert_target(
        &calls,
        "src/commands/pinCreator.ts",
        3,
        "Pin.findOrCreateWithCtx",
        "src/models/base/Model.ts:Model.findOrCreateWithCtx",
    );
}
