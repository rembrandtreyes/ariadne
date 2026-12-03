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

#[test]
fn a_class_got_from_a_dependency_injection_container_is_an_instance_of_it() {
    let calls = index(&[
        (
            "src/user.service.ts",
            "export class UserService {\n\
             \x20 run(): number { return 1 }\n\
             }\n",
        ),
        (
            "src/user.service.spec.ts",
            "import { Test } from '@nestjs/testing';\n\
             import { TestBed } from '@angular/core/testing';\n\
             import { UserService } from './user.service';\n\
             \n\
             it('runs', async () => {\n\
             \x20 const module = await Test.createTestingModule({ providers: [UserService] }).compile();\n\
             \x20 const service = module.get<UserService>(UserService);\n\
             \x20 service.run();\n\
             \x20 const resolved = await module.resolve(UserService, undefined);\n\
             \x20 resolved.run();\n\
             \x20 TestBed.inject(UserService).run();\n\
             \x20 const limit = settings.get(LIMIT);\n\
             \x20 limit.run();\n\
             \x20 const named = registry.get(serviceName);\n\
             \x20 named.run();\n\
             });\n",
        ),
    ]);
    let spec = "src/user.service.spec.ts";
    let run = "src/user.service.ts:UserService.run";
    assert_target(&calls, spec, 8, "service.run", run);
    assert_target(&calls, spec, 10, "resolved.run", run);
    assert_target(&calls, spec, 11, "TestBed.inject(UserService).run", run);
    // A constant (`LIMIT`) and a local value are not classes.
    assert_eq!(call(&calls, spec, 13, "limit.run").target, None);
    assert_eq!(call(&calls, spec, 15, "named.run").target, None);
}

#[test]
fn a_spy_on_a_method_is_a_call_of_it() {
    let calls = index(&[
        (
            "src/user.service.ts",
            "export class UserService {\n\
             \x20 save(): void {}\n\
             \x20 load(): void {}\n\
             }\n",
        ),
        (
            "src/api.ts",
            "export function fetchUser(): string { return 'ada' }\n",
        ),
        (
            "src/user.service.test.ts",
            "import { vi, it } from 'vitest';\n\
             import * as api from './api';\n\
             import { UserService } from './user.service';\n\
             \n\
             it('spies', () => {\n\
             \x20 const service = new UserService();\n\
             \x20 vi.spyOn(service, 'save');\n\
             \x20 jest.spyOn(UserService.prototype, \"load\");\n\
             \x20 vi.spyOn(api, 'fetchUser').mockReturnValue('grace');\n\
             \x20 vi.spyOn(console, 'log');\n\
             });\n",
        ),
    ]);
    let test = "src/user.service.test.ts";
    assert_target(
        &calls,
        test,
        7,
        "service.save",
        "src/user.service.ts:UserService.save",
    );
    assert_target(
        &calls,
        test,
        8,
        "UserService.prototype.load",
        "src/user.service.ts:UserService.load",
    );
    assert_target(&calls, test, 9, "api.fetchUser", "src/api.ts:fetchUser");
    assert_eq!(call(&calls, test, 10, "console.log").target, None);
}

#[test]
fn names_taken_from_an_awaited_dynamic_import_are_imports() {
    // vitest tests load the module under test after `vi.mock` this way.
    let calls = index(&[
        (
            "src/autosignin.ts",
            "export async function afterVerification(ctx: object): Promise<void> {}\n\
             export function label(): string { return 'x' }\n",
        ),
        (
            "src/autosignin.test.ts",
            "import { it, vi } from 'vitest';\n\
             vi.mock('./db');\n\
             \n\
             it('signs in', async () => {\n\
             \x20 const { afterVerification } = await import('./autosignin');\n\
             \x20 await afterVerification({});\n\
             \x20 const module = await import('./autosignin');\n\
             \x20 module.label();\n\
             });\n",
        ),
    ]);
    let test = "src/autosignin.test.ts";
    assert_target(
        &calls,
        test,
        6,
        "afterVerification",
        "src/autosignin.ts:afterVerification",
    );
    assert_target(&calls, test, 8, "module.label", "src/autosignin.ts:label");
}

#[test]
fn a_method_of_the_object_a_factory_returns_is_reached_through_it() {
    let calls = index(&[
        (
            "src/store.ts",
            "export function createStore() {\n\
             \x20 return {\n\
             \x20   save(): void {},\n\
             \x20 };\n\
             }\n\
             export function count(): number {\n\
             \x20 return 1;\n\
             }\n",
        ),
        (
            "src/store.test.ts",
            "import { createStore, count } from './store';\n\
             \n\
             it('saves', () => {\n\
             \x20 const store = createStore();\n\
             \x20 store.save();\n\
             \x20 const n = count();\n\
             \x20 n.save();\n\
             });\n",
        ),
    ]);
    let test = "src/store.test.ts";
    assert_target(
        &calls,
        test,
        5,
        "store.save",
        "src/store.ts:createStore.save",
    );
    // A number has no `save`, though a function of the file returns one.
    assert_eq!(call(&calls, test, 7, "n.save").target, None);
}

#[test]
fn a_variable_declared_without_a_type_takes_the_type_first_assigned_to_it() {
    // The usual shape of a test suite: set up in `beforeEach`, used in `it`.
    let calls = index(&[
        (
            "src/user.service.ts",
            "export class UserService {\n\
             \x20 run(): number { return 1 }\n\
             }\n",
        ),
        (
            "src/user.service.spec.js",
            "import { UserService } from './user.service';\n\
             \n\
             describe('UserService', () => {\n\
             \x20 let service;\n\
             \x20 beforeEach(() => {\n\
             \x20   service = new UserService();\n\
             \x20 });\n\
             \x20 it('runs', () => {\n\
             \x20   service.run();\n\
             \x20 });\n\
             });\n",
        ),
    ]);
    assert_target(
        &calls,
        "src/user.service.spec.js",
        9,
        "service.run",
        "src/user.service.ts:UserService.run",
    );
}

#[test]
fn a_namespace_beside_a_type_of_the_same_name_holds_functions() {
    // `type Result = …` and `namespace Result { … }` are one name in two
    // spaces: the type in annotations, the namespace in expressions.
    let calls = index(&[
        (
            "src/result.ts",
            "export class Bad<A> {\n\
             \x20 map<B>(_: (a: A) => B): Result<B> { return new Bad<B>() }\n\
             }\n\
             export class Good<A> {\n\
             \x20 constructor(readonly value: A) {}\n\
             \x20 map<B>(f: (a: A) => B): Result<B> { return Result.ok(f(this.value)) }\n\
             }\n\
             export type Result<A> = Bad<A> | Good<A>\n\
             export namespace Result {\n\
             \x20 export function ok<A>(value: A): Result<A> { return new Good(value) }\n\
             \x20 export const err = <A>(): Result<A> => new Bad<A>()\n\
             \x20 export function wrap<A>(value: A): Result<A> { return ok(value) }\n\
             \x20 export namespace Async {\n\
             \x20   export function all(): void {}\n\
             \x20 }\n\
             }\n",
        ),
        (
            "src/use.ts",
            "import { Result } from './result'\n\
             export function run(): Result<number> {\n\
             \x20 const r = Result.ok(1)\n\
             \x20 r.map((v) => v + 1)\n\
             \x20 Result.Async.all()\n\
             \x20 return Result.err()\n\
             }\n",
        ),
    ]);
    assert_target(
        &calls,
        "src/use.ts",
        3,
        "Result.ok",
        "src/result.ts:Result.ok",
    );
    assert_target(
        &calls,
        "src/use.ts",
        5,
        "Result.Async.all",
        "src/result.ts:Result.Async.all",
    );
    assert_target(
        &calls,
        "src/use.ts",
        6,
        "Result.err",
        "src/result.ts:Result.err",
    );
    // What `Result.ok` returns is the union its declared type names: each
    // member declares `map`, and the call runs one of them.
    let mapped = call(&calls, "src/use.ts", 4, "r.map");
    assert_eq!(mapped.resolution, "receiver_union", "{mapped:?}");
    assert_eq!(
        mapped.targets,
        ["src/result.ts:Bad.map", "src/result.ts:Good.map"],
        "{mapped:?}"
    );
    // Inside the namespace its members are in scope, and in a class of the
    // file the namespace is reached by its name.
    assert_target(&calls, "src/result.ts", 12, "ok", "src/result.ts:Result.ok");
    assert_target(
        &calls,
        "src/result.ts",
        6,
        "Result.ok",
        "src/result.ts:Result.ok",
    );
}

#[test]
fn calls_at_file_level_are_not_the_namespaces() {
    let calls = index(&[(
        "src/a.ts",
        "export namespace N {\n\
         \x20 export function f(): void {}\n\
         }\n\
         N.f()\n",
    )]);
    let c = call(&calls, "src/a.ts", 4, "N.f");
    assert_eq!(c.caller, "<module>", "{c:?}");
    assert_eq!(c.target.as_deref(), Some("src/a.ts:N.f"));
}

#[test]
fn awaiting_a_thenable_class_gives_what_it_resolves_to() {
    // A class that implements `PromiseLike<T>` (or extends `Promise<T>`)
    // gives `T` when awaited, as a promise does.
    let calls = index(&[(
        "src/task.ts",
        "export class Item {\n\
         \x20 name(): string { return '' }\n\
         }\n\
         export class Task<T> implements PromiseLike<T> {\n\
         \x20 then<R>(f: (value: T) => R): PromiseLike<R> { throw f }\n\
         \x20 name(): string { return 'task' }\n\
         }\n\
         export class ItemTask extends Task<Item> {}\n\
         export class Load extends Promise<Item> {}\n\
         export async function run(task: Task<Item>, sub: ItemTask, load: Load, raw: Awaited<Task<Item>>) {\n\
         \x20 (await task).name()\n\
         \x20 task.name()\n\
         \x20 const item = await sub\n\
         \x20 item.name()\n\
         \x20 ;(await load).name()\n\
         \x20 raw.name()\n\
         }\n",
    )]);
    assert_target(
        &calls,
        "src/task.ts",
        11,
        "(awaittask).name",
        "src/task.ts:Item.name",
    );
    assert_target(
        &calls,
        "src/task.ts",
        12,
        "task.name",
        "src/task.ts:Task.name",
    );
    assert_target(
        &calls,
        "src/task.ts",
        14,
        "item.name",
        "src/task.ts:Item.name",
    );
    assert_target(
        &calls,
        "src/task.ts",
        15,
        "(awaitload).name",
        "src/task.ts:Item.name",
    );
    assert_target(
        &calls,
        "src/task.ts",
        16,
        "raw.name",
        "src/task.ts:Item.name",
    );
}

#[test]
fn a_namespace_merged_with_a_class_or_enum_adds_to_its_members() {
    // TypeScript merges `namespace X` into the class, enum or function `X`
    // of the same scope, and two `namespace X` blocks into one.
    let calls = index(&[
        (
            "src/period.ts",
            "export enum Period { Year = 'year', Quarter = 'quarter' }\n\
             export namespace Period {\n\
             \x20 export function rank(p: Period): number { return p === Period.Year ? 0 : 1 }\n\
             }\n\
             export class Line {\n\
             \x20 static empty(): Line { return new Line() }\n\
             \x20 version(): number { return 1 }\n\
             }\n\
             export namespace Line {\n\
             \x20 export function fromRow(row: string): Line { return new Line() }\n\
             \x20 export interface Props { id: string }\n\
             }\n\
             export function make() {}\n\
             export namespace make { export function twice() {} }\n\
             export namespace Ids { export function next() {} }\n\
             export namespace Ids { export function reset() {} }\n",
        ),
        (
            "src/use.ts",
            "import { Period, Line, make, Ids } from './period'\n\
             export function run(props: Line.Props) {\n\
             \x20 Period.rank(Period.Year)\n\
             \x20 const line = Line.fromRow(props.id)\n\
             \x20 line.version()\n\
             \x20 Line.empty()\n\
             \x20 make.twice()\n\
             \x20 Ids.next()\n\
             \x20 Ids.reset()\n\
             }\n",
        ),
    ]);
    assert_target(
        &calls,
        "src/use.ts",
        3,
        "Period.rank",
        "src/period.ts:Period.rank",
    );
    assert_target(
        &calls,
        "src/use.ts",
        4,
        "Line.fromRow",
        "src/period.ts:Line.fromRow",
    );
    assert_target(
        &calls,
        "src/use.ts",
        5,
        "line.version",
        "src/period.ts:Line.version",
    );
    assert_target(
        &calls,
        "src/use.ts",
        6,
        "Line.empty",
        "src/period.ts:Line.empty",
    );
    assert_target(
        &calls,
        "src/use.ts",
        7,
        "make.twice",
        "src/period.ts:make.twice",
    );
    assert_target(
        &calls,
        "src/use.ts",
        8,
        "Ids.next",
        "src/period.ts:Ids.next",
    );
    assert_target(
        &calls,
        "src/use.ts",
        9,
        "Ids.reset",
        "src/period.ts:Ids.reset",
    );
}

#[test]
fn a_mock_from_a_mocking_library_stands_for_what_it_mocks() {
    // A test that mocks a class calls its methods through the mock; the
    // compiler links those calls to the class, and so does the index.
    let calls = index(&[
        (
            "src/repo.ts",
            "export class Repo {\n\
             \x20 find(id: string): string { return id }\n\
             }\n\
             export class Mailer {\n\
             \x20 send(to: string): void {}\n\
             }\n",
        ),
        (
            "src/repo.spec.ts",
            "import { mock, instance, when } from 'ts-mockito'\n\
             import { createMock } from '@golevelup/ts-jest'\n\
             import { mockDeep } from 'jest-mock-extended'\n\
             import { Repo, Mailer } from './repo'\n\
             const repo = mock(Repo)\n\
             const real = instance(repo)\n\
             const direct = instance(mock(Repo))\n\
             const mailer = createMock<Mailer>()\n\
             const deep = mockDeep<Repo>()\n\
             when(repo.find('a')).thenReturn('b')\n\
             real.find('a')\n\
             direct.find('b')\n\
             mailer.send('x')\n\
             deep.find('c')\n",
        ),
        (
            "src/other.spec.ts",
            "import { mock } from 'some-other-lib'\n\
             import { Repo } from './repo'\n\
             const repo = mock(Repo)\n\
             repo.find('a')\n",
        ),
        (
            "src/own.spec.ts",
            "import { Mailer } from './repo'\n\
             function mock(_: unknown): Mailer { return new Mailer() }\n\
             const repo = mock(Mailer)\n\
             repo.send('a')\n",
        ),
    ]);
    for line in [10, 11, 12, 14] {
        let name = match line {
            10 => "repo.find",
            11 => "real.find",
            12 => "direct.find",
            _ => "deep.find",
        };
        assert_target(
            &calls,
            "src/repo.spec.ts",
            line,
            name,
            "src/repo.ts:Repo.find",
        );
    }
    assert_target(
        &calls,
        "src/repo.spec.ts",
        13,
        "mailer.send",
        "src/repo.ts:Mailer.send",
    );
    assert_unlinked(&calls, "src/other.spec.ts", 4, "repo.find", "unknown");
    // A `mock` the repository defines returns what it declares.
    assert_target(
        &calls,
        "src/own.spec.ts",
        4,
        "repo.send",
        "src/repo.ts:Mailer.send",
    );
}

#[test]
fn what_a_factory_returns_in_an_object_is_reached_through_it() {
    // The usual test factory: build the subject and its collaborators and
    // return them together.
    let calls = index(&[
        (
            "src/svc.ts",
            "export class Repo {\n\
             \x20 find(): string { return '' }\n\
             }\n\
             export class Service {\n\
             \x20 constructor(private repo: Repo) {}\n\
             \x20 run(): void {}\n\
             }\n",
        ),
        (
            "src/svc.test.ts",
            "import { Repo, Service } from './svc'\n\
             function createService() {\n\
             \x20 const repo = new Repo()\n\
             \x20 const service = new Service(repo)\n\
             \x20 return { service, repo, label: 'x', 'spare': new Repo() }\n\
             }\n\
             describe('service', () => {\n\
             \x20 function setup() {\n\
             \x20   const service = new Service(new Repo())\n\
             \x20   const rows = [1, 2].map((n) => { return { n, row: new Repo() } })\n\
             \x20   return { service, rows }\n\
             \x20 }\n\
             \x20 it('runs', () => {\n\
             \x20   const { service, repo } = createService()\n\
             \x20   service.run()\n\
             \x20   repo.find()\n\
             \x20   createService().spare.find()\n\
             \x20   const env = setup()\n\
             \x20   env.service.run()\n\
             \x20   setup().row.find()\n\
             \x20 })\n\
             })\n",
        ),
    ]);
    let test = "src/svc.test.ts";
    assert_target(&calls, test, 15, "service.run", "src/svc.ts:Service.run");
    assert_target(&calls, test, 16, "repo.find", "src/svc.ts:Repo.find");
    assert_target(
        &calls,
        test,
        17,
        "createService().spare.find",
        "src/svc.ts:Repo.find",
    );
    assert_target(
        &calls,
        test,
        19,
        "env.service.run",
        "src/svc.ts:Service.run",
    );
    // What a callback inside the factory returns is not the factory's.
    assert_eq!(call(&calls, test, 20, "setup().row.find").target, None);
}

#[test]
fn a_comment_before_a_parenthesised_value_hides_nothing() {
    // `( // lint note\n <button … /> )`: the element follows the comment.
    let calls = index(&[(
        "src/List.tsx",
        "export function label(v: string): string { return v }\n\
         export function List({ items }: { items: string[] }) {\n\
         \x20 return (\n\
         \x20   // a note for the linter\n\
         \x20   <ul>\n\
         \x20     {items.map((item) => (\n\
         \x20       // another note\n\
         \x20       <li key={item}>{label(item)}</li>\n\
         \x20     ))}\n\
         \x20   </ul>\n\
         \x20 )\n\
         }\n",
    )]);
    assert_target(&calls, "src/List.tsx", 8, "label", "src/List.tsx:label");
}

#[test]
fn a_let_given_another_function_is_not_the_one_it_started_with() {
    // `resolve` starts as a placeholder and is given the promise's resolver:
    // a call through the returned object does not reach the placeholder.
    let calls = index(&[(
        "src/deferred.test.ts",
        "function deferred() {\n\
         \x20 let resolve: () => void = () => {}\n\
         \x20 const promise = new Promise<void>((done) => { resolve = done })\n\
         \x20 const settle = () => {}\n\
         \x20 return { promise, resolve, settle }\n\
         }\n\
         it('settles', () => {\n\
         \x20 const job = deferred()\n\
         \x20 job.resolve()\n\
         \x20 job.settle()\n\
         })\n",
    )]);
    let test = "src/deferred.test.ts";
    assert_eq!(call(&calls, test, 9, "job.resolve").target, None);
    assert_target(
        &calls,
        test,
        10,
        "job.settle",
        "src/deferred.test.ts:deferred.settle",
    );
}

#[test]
fn calls_in_decorators_are_recorded_for_what_they_decorate() {
    // A decorator's arguments run code: `useFactory` builds a provider, a
    // guard is constructed. Class and member decorators run as the class is
    // defined and belong to it; a parameter's belong to its function.
    let calls = index(&[(
        "src/app.ts",
        "import { Module, UseGuards, Get, Inject } from '@nestjs/common'\n\
         export function makeClient(url: string) { return url }\n\
         export function guard() { return true }\n\
         export function cached() { return (t: any) => t }\n\
         export function token() { return 'T' }\n\
         @Module({ providers: [{ provide: 'C', useFactory: () => makeClient('x') }] })\n\
         export class AppModule {}\n\
         export class Api {\n\
         \x20 @UseGuards(guard())\n\
         \x20 @Get()\n\
         \x20 list() { return 1 }\n\
         \x20 @cached() name: string = ''\n\
         \x20 constructor(@Inject(token()) private readonly c: string) {}\n\
         }\n",
    )]);
    let file = "src/app.ts";
    assert_target(&calls, file, 6, "makeClient", "src/app.ts:makeClient");
    assert_eq!(call(&calls, file, 6, "Module").resolution, "external");
    assert_target(&calls, file, 9, "guard", "src/app.ts:guard");
    assert_eq!(call(&calls, file, 9, "guard").caller, "Api");
    assert_target(&calls, file, 12, "cached", "src/app.ts:cached");
    assert_target(&calls, file, 13, "token", "src/app.ts:token");
    assert_eq!(call(&calls, file, 13, "token").caller, "Api.constructor");
}

#[test]
fn instanceof_narrows_in_a_conditional_expression_and_after_and() {
    let calls = index(&[(
        "src/errors.ts",
        "export class RequestError extends Error {\n\
         \x20 context(): string { return '' }\n\
         }\n\
         export function describe(error: unknown): string {\n\
         \x20 const a = error instanceof RequestError ? error.context() : ''\n\
         \x20 const b = error instanceof RequestError && error.context()\n\
         \x20 return a + b\n\
         }\n",
    )]);
    let file = "src/errors.ts";
    assert_target(
        &calls,
        file,
        5,
        "error.context",
        "src/errors.ts:RequestError.context",
    );
    assert_target(
        &calls,
        file,
        6,
        "error.context",
        "src/errors.ts:RequestError.context",
    );
}

#[test]
fn a_call_on_a_union_is_linked_to_each_members_method() {
    // `s.area()` on `Circle | Square` runs `Circle.area` or `Square.area`,
    // whichever the value is: a link to each, marked as one of several.
    let calls = index(&[(
        "src/shapes.ts",
        "import { Remote } from 'remote-lib'\n\
         export class Circle { area(): number { return 1 } }\n\
         export class Square { area(): number { return 2 } }\n\
         export class Line { area(): number { return 0 } }\n\
         export class Held { area = () => 3 }\n\
         export class Given { constructor(readonly area: () => number) {} }\n\
         export type Shape = Circle | Square\n\
         export function run(s: Shape, t: Circle | Square | Line, o: Circle | Remote, h: Circle | Held, g: Circle | Given, u: Circle | Circle) {\n\
         \x20 s.area()\n\
         \x20 t.area()\n\
         \x20 o.area()\n\
         \x20 h.area()\n\
         \x20 g.area()\n\
         \x20 u.area()\n\
         }\n",
    )]);
    let s = call(&calls, "src/shapes.ts", 9, "s.area");
    assert_eq!(s.resolution, "receiver_union", "{s:?}");
    assert_eq!(
        s.targets,
        ["src/shapes.ts:Circle.area", "src/shapes.ts:Square.area"],
        "{s:?}"
    );
    let t = call(&calls, "src/shapes.ts", 10, "t.area");
    assert_eq!(t.resolution, "receiver_union", "{t:?}");
    assert_eq!(t.targets.len(), 3, "{t:?}");
    // A member from outside the repository runs code no link can name; the
    // members in the repository are still linked.
    let o = call(&calls, "src/shapes.ts", 11, "o.area");
    assert_eq!(o.resolution, "receiver_union", "{o:?}");
    assert_eq!(o.targets, ["src/shapes.ts:Circle.area"], "{o:?}");
    // A field the class gives a function is that function.
    let h = call(&calls, "src/shapes.ts", 12, "h.area");
    assert_eq!(h.resolution, "receiver_union", "{h:?}");
    assert_eq!(
        h.targets,
        ["src/shapes.ts:Circle.area", "src/shapes.ts:Held.area"],
        "{h:?}"
    );
    // A field given its function from outside calls whatever it holds: the
    // call stays undecided.
    assert_unlinked(&calls, "src/shapes.ts", 13, "g.area", "ambiguous");
    // The same type twice is one type.
    let u = call(&calls, "src/shapes.ts", 14, "u.area");
    assert_eq!(u.resolution, "receiver_type", "{u:?}");
}
