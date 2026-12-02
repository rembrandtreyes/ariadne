// TypeScript that compiles (TypeScript 5.x) and that tree-sitter-typescript
// 0.23.2 cannot read as written. Every construct here once produced an
// ERROR or MISSING node; the parser must read the whole file cleanly.
import { beforeEach, describe, expect, expectTypeOf, it, vi } from "vitest";
import config from "./config.json" with { type: "json" };
import legacy from "./legacy.json" assert { type: "json" };
import type { Options } from "./options" with { "resolution-mode": "import" };
import { build, type Built } from "./build";

export type * from "./types";
export type * as Types from "./types";
export { schema } from "./schema.json" with { type: "json" };
export * from "./data.json" with { type: "json" };

// vitest's mock factories: an import type among type arguments, then a call.
vi.mock("./build", async (importOriginal) => {
  const actual = await importOriginal<typeof import("./build")>();
  return { ...actual, build: vi.fn() };
});
vi.mock(import("./options"), async (original) => ({ ...(await original()) }));
const actualOptions = await vi.importActual<typeof import("./options")>("./options");
const loaded = await load<import("./build").Built>();
const runner = await runnerImport<typeof import("./fixtures/basic")>(
  fixture("cjs.js"),
);

// Generic arrow functions, assertions, `satisfies`.
const identity = <T>(value: T): T => value;
const pair = async <A, B>(a: A, b: B) => [a, b] as const;
const asserted = <string>actualOptions.name;
const constant = <const>["a", "b"];
const settings = { retries: 3 } satisfies Partial<Options>;
const narrowed = { mode: "fast" } as const satisfies Record<string, string>;

// Explicit resource management.
function open() {
  using handle = acquire();
  return handle.id;
}
async function connect() {
  await using connection = await acquireAsync();
  return connection;
}

// Decorators, auto-accessors, variance and `const` type parameters.
@Injectable()
export class Service<in out T, const U extends readonly unknown[]> {
  @Inject() accessor client!: Client;
  static accessor instances = 0;
  @Observable() static accessor current: Service<unknown, []> | null = null;
  private accessor cache = new Map<string, T>();
  constructor(@Inject(TOKEN) private readonly token: string) {}
  @Get(":id")
  find(@Param("id") id: string): U | undefined {
    return undefined;
  }
}
export @Sealed class Sealed {}
interface Producer<out T> {
  make(): T;
}
type Consumer<in T> = (value: T) => void;

// Tagged templates with type arguments.
const rows = await sql<{ id: string; total: number }[]>`SELECT id, total FROM orders`;
const [{ now }] = await prisma.$queryRaw<{ now: Date }[]>`SELECT now() AS "now"`;
const Wrapper = styled.div<{ $wide: boolean }>`
  width: ${(p) => (p.$wide ? "100%" : "50%")};
`;

describe("build", () => {
  beforeEach(() => {
    vi.mocked(build).mockReset();
  });

  it("builds", () => {
    const built: Built = build(config, legacy, settings, narrowed, identity(1), constant);
    expect(vi.mocked(build)).toHaveBeenCalledWith<[unknown]>(config);
    expectTypeOf<typeof built>().toEqualTypeOf<Built>();
    expect(pair(rows, now)).toBeDefined();
    expect(asserted).toBe(Wrapper);
    expect(open() + connect() + loaded + runner).toBeTruthy();
  });
});
