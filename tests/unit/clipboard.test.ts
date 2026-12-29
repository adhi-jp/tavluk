import { afterEach, expect, test, vi } from "vitest";
import { ipc } from "../../src/lib/ipc";
import { deferred } from "./deferred";

afterEach(() => vi.unstubAllGlobals());

function clipboard() {
  const first = deferred<void>();
  const read = deferred<void>();
  let value = "0";
  const invoke = vi.fn(async (command: string, args: { text: string }) => {
    if (command === "copy_text") {
      if (args.text === "1") await first.promise;
      value = args.text;
    } else {
      expect(command).toBe("paste_text");
      await read.promise;
      return value;
    }
  });
  vi.stubGlobal("window", { __TAURI_INTERNALS__: { invoke } });
  return { first, read, invoke };
}

test("a paste between two copies reads the first even when both clipboard operations take time", async () => {
  const { first, read, invoke } = clipboard();
  const a = ipc.copy("1");
  const paste = ipc.paste();
  const b = ipc.copy("2");
  await vi.waitFor(() => expect(invoke).toHaveBeenCalledTimes(1));
  first.resolve();
  await a;
  await vi.waitFor(() => expect(invoke).toHaveBeenCalledTimes(2));
  read.resolve();
  expect(await paste).toBe("1");
  await b;
  expect(await ipc.paste()).toBe("2");
});

test("a failed copy cancels waiting reads without blocking the next copy and paste", async () => {
  const { first, read, invoke } = clipboard();
  const results = Promise.allSettled([ipc.copy("1"), ipc.paste(), ipc.paste(), ipc.copy("2"), ipc.paste()]);
  first.reject("busy");
  read.resolve();
  const failed = { status: "rejected", reason: "busy" };
  expect(await results).toEqual([failed, failed, failed,
    { status: "fulfilled", value: undefined }, { status: "fulfilled", value: "2" }]);
  expect(invoke.mock.calls.map(([name]) => name)).toEqual(["copy_text", "copy_text", "paste_text"]);
});

test("a fresh paste can retry after a clipboard error", async () => {
  const { first, read, invoke } = clipboard();
  first.reject("busy");
  await expect(ipc.copy("1")).rejects.toBe("busy");
  invoke.mockRejectedValueOnce("busy");
  await expect(ipc.paste()).rejects.toBe("busy");
  read.resolve();
  expect(await ipc.paste()).toBe("0");
});
