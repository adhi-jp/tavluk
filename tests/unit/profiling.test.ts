import { afterEach, expect, test, vi } from "vitest";
import { ipc } from "../../src/lib/ipc";
import { Profiling, Timeline } from "../../src/lib/profiling.svelte";

afterEach(() => { vi.restoreAllMocks(); vi.unstubAllGlobals(); });

test("only the most recent fixed number of numeric samples is kept", () => {
  let frame!: () => void;
  vi.stubGlobal("requestAnimationFrame", (f: () => void) => { frame = f; return 1; });
  vi.stubGlobal("cancelAnimationFrame", vi.fn());
  const now = vi.spyOn(performance, "now").mockReturnValue(100);
  const trace = new Timeline();
  for (let i = 0; i < 32768; i++) trace.record(11, i);
  now.mockReturnValue(142);
  frame();
  const page = trace.snapshot();
  expect(page.lost).toBe(16385);
  expect(page.rows.length).toBe(16384);
  expect(page.rows[0]).toEqual([0, 11, 16385, 0]);
  expect(page.rows.at(-1)).toEqual([42, 14, 1, 42000]);
  trace.clear();
  trace.record(11, 42);
  expect(trace.snapshot()).toEqual({ rows: [], lost: 0 });
  expect(cancelAnimationFrame).toHaveBeenCalledWith(1);
});

test("saving is explicit and failures or cancellation preserve the active buffer", async () => {
  vi.stubGlobal("requestAnimationFrame", vi.fn(() => 2));
  vi.stubGlobal("cancelAnimationFrame", vi.fn());
  const switcher = vi.spyOn(ipc, "setProfiling").mockResolvedValueOnce(7).mockResolvedValueOnce(0);
  const save = vi.spyOn(ipc, "saveProfile").mockResolvedValueOnce(false).mockRejectedValueOnce("EIO").mockResolvedValueOnce(true);
  const p = new Profiling();
  await p.save();
  expect(save).not.toHaveBeenCalled();
  await p.toggle(2);
  p.timeline!.record(11, 3);
  expect(save).not.toHaveBeenCalled();
  await p.save();
  expect(p.saved).toBe(false);
  await p.save();
  expect(p.error).toBe("EIO");
  await p.save();
  expect(p.saved).toBe(true);
  expect(p.error).toBe("");
  expect(save).toHaveBeenLastCalledWith(7, { rows: [[expect.any(Number), 11, 3, 0]], lost: 0 });
  await p.toggle(2);
  expect(switcher.mock.calls).toEqual([[2, true], [2, false]]);
  expect(p.timeline).toBeUndefined();
  expect(p.session).toBe(0);
});
