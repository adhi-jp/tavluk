import { expect, test, vi } from "vitest";
import { AgentReviews, reviewValue, type AgentReview } from "../../src/lib/agent-reviews.svelte";
import { Workspace } from "../../src/lib/workspace.svelte";
import fixture from "../fixtures/agent-reviews.json";
import { deferred } from "./deferred";

const read = fixture.read as AgentReview;
const profile = fixture.profile as AgentReview;
const setting: AgentReview = {
  ...profile,
  id: "setting-1",
  preview: {
    type: "setting",
    changes: [{ field: "terminal.font_size", before: 16, after: 18 }],
    was_explicit: true,
    will_be_explicit: true,
  },
};

function setup(...pending: AgentReview[]) {
  const fetch = vi.fn<() => Promise<AgentReview[]>>().mockResolvedValue(pending);
  const submit = vi.fn<(id: string, approve: boolean) => Promise<unknown>>();
  return { reviews: new AgentReviews(fetch, submit), fetch, submit };
}

test("incoming requests wait for an explicit open and closing the review leaves requests pending", async () => {
  const { reviews, fetch, submit } = setup(read);
  await reviews.refresh();
  expect(fetch).not.toHaveBeenCalled();
  await reviews.configure(true);
  expect(reviews.list).toEqual([read]);
  expect(reviews.visible).toBe(false);
  expect(reviews.request).toBeUndefined();

  reviews.open();
  expect(reviews.request).toEqual(read);
  reviews.close();
  expect(reviews.visible).toBe(false);
  expect(reviews.list).toEqual([read]);
  expect(submit).not.toHaveBeenCalled();
});

test("the same request cannot be submitted twice or replaced by another request while deciding", async () => {
  const { reviews, fetch, submit } = setup(read, profile);
  const result = deferred<unknown>();
  submit.mockReturnValueOnce(result.promise);
  await reviews.configure(true);
  reviews.open();
  const request = reviews.request!;

  const deciding = reviews.decide(request, true);
  reviews.select(profile.id);
  reviews.close();
  await reviews.decide(request, false);
  expect(reviews.request).toBe(request);
  expect(reviews.visible).toBe(true);
  expect(submit).toHaveBeenCalledExactlyOnceWith(read.id, true);

  fetch.mockResolvedValue([profile]);
  result.resolve("allowed");
  await deciding;
  expect(reviews.outcome).toBe("allowed");
  expect(reviews.request).toBeUndefined();
  expect(reviews.list).toEqual([profile]);
});

test("an expired request requires an explicit review of its replacement", async () => {
  const { reviews, fetch, submit } = setup(profile);
  submit.mockResolvedValueOnce("stale");
  await reviews.configure(true);
  reviews.open();

  const replacement = { ...profile, id: "profile-2" };
  fetch.mockResolvedValue([replacement]);
  await reviews.decide(reviews.request!, true);
  expect(reviews.outcome).toBe("stale");
  expect(reviews.request).toBeUndefined();
  expect(reviews.list).toEqual([replacement]);
  reviews.select(replacement.id);
  fetch.mockResolvedValue([]);
  submit.mockResolvedValueOnce("refused");
  await reviews.decide(reviews.request!, false);
  expect(reviews.outcome).toBe("refused");
  expect(submit.mock.calls).toEqual([[profile.id, true], [replacement.id, false]]);
});

test.each([
  { request: read, approve: true, reply: "allowed", outcome: "allowed" },
  { request: setting, approve: true, reply: "saved", outcome: "saved" },
  { request: profile, approve: true, reply: "saved", outcome: "saved" },
  { request: profile, approve: false, reply: "refused", outcome: "refused" },
  { request: profile, approve: false, reply: "stale", outcome: "stale" },
  { request: read, approve: true, reply: "not_applied", outcome: "not_applied" },
  { request: setting, approve: true, reply: "not_applied", outcome: "not_applied" },
  { request: profile, approve: true, reply: "unknown", outcome: "unknownWrite" },
  { request: read, approve: true, reply: "unknown", outcome: "unknownRead" },
  { request: setting, approve: false, reply: "unknown", outcome: "unknownDeny" },
  { request: read, approve: true, reply: "saved", outcome: "unknownRead" },
  { request: setting, approve: true, reply: "allowed", outcome: "unknownWrite" },
  { request: setting, approve: false, reply: "saved", outcome: "unknownDeny" },
  { request: read, approve: false, reply: "allowed", outcome: "unknownDeny" },
  { request: profile, approve: false, reply: "not_applied", outcome: "unknownDeny" },
  { request: setting, approve: true, reply: "refused", outcome: "unknownWrite" },
  { request: profile, approve: true, reply: true, outcome: "unknownWrite" },
  { request: read, approve: true, reply: false, outcome: "unknownRead" },
  { request: profile, approve: false, reply: "unexpected", outcome: "unknownDeny" },
])("a $request.preview.type decision ($approve) with $reply reports $outcome after the selection disappears", async (
  { request, approve, reply, outcome },
) => {
  const { reviews, fetch, submit } = setup(request);
  const pendingDecision = deferred<unknown>();
  submit.mockReturnValueOnce(pendingDecision.promise);
  await reviews.configure(true);
  reviews.open();

  const deciding = reviews.decide(reviews.request!, approve);
  fetch.mockResolvedValue([]);
  await reviews.refresh();
  expect(reviews.request).toBeUndefined();
  expect(reviews.outcome).toBeUndefined();

  pendingDecision.resolve(reply);
  await deciding;
  expect(reviews.outcome).toBe(outcome);
  expect(submit).toHaveBeenCalledExactlyOnceWith(request.id, approve);
});

test.each([
  { request: read, approve: true, outcome: "unknownRead" },
  { request: profile, approve: true, outcome: "unknownWrite" },
  { request: setting, approve: false, outcome: "unknownDeny" },
])("an IPC error reports $outcome without resending the decision", async ({ request, approve, outcome }) => {
  const { reviews, submit } = setup(request);
  submit.mockRejectedValueOnce(new Error());
  await reviews.configure(true);
  reviews.open();

  await reviews.decide(reviews.request!, approve);
  expect(reviews.outcome).toBe(outcome);
  expect(reviews.request).toBeUndefined();
  expect(submit).toHaveBeenCalledExactlyOnceWith(request.id, approve);
});

test("a confirmed save is visible during refresh and survives a disconnect", async () => {
  const { reviews, fetch, submit } = setup(profile);
  const refreshStarted = deferred<void>();
  const pendingRefresh = deferred<AgentReview[]>();
  await reviews.configure(true);
  reviews.open();
  fetch.mockImplementationOnce(() => {
    refreshStarted.resolve();
    return pendingRefresh.promise;
  });
  submit.mockResolvedValueOnce("saved");

  const deciding = reviews.decide(reviews.request!, true);
  await refreshStarted.promise;
  expect(reviews.loading).toBe(true);
  expect(reviews.deciding).toBe(false);
  expect(reviews.outcome).toBe("saved");

  reviews.configure(false);
  pendingRefresh.resolve([]);
  await deciding;
  expect(reviews.outcome).toBe("saved");
  expect(submit).toHaveBeenCalledExactlyOnceWith(profile.id, true);
});

test("changes received while loading invalidate the prior list and stale decisions", async () => {
  const { reviews, fetch, submit } = setup(read);
  await reviews.configure(true);
  reviews.open();
  const request = reviews.request!;
  const slow = deferred<AgentReview[]>();
  const current = { ...read, generation: read.generation + 1, conversation: "efab7743" };
  fetch.mockReturnValueOnce(slow.promise).mockResolvedValue([current]);
  const loading = reviews.refresh();
  void reviews.refresh();

  await reviews.decide(request, true);
  expect(submit).not.toHaveBeenCalled();
  slow.resolve([read]);
  await loading;
  expect(reviews.list).toEqual([current]);
  expect(reviews.request).toBeUndefined();
  expect(reviews.outcome).toBe("stale");
  await reviews.decide(request, true);
  expect(submit).not.toHaveBeenCalled();
});

test("disconnect drops visible values and a reload fetches current requests", async () => {
  const { reviews, fetch, submit } = setup(read);
  await reviews.configure(true);
  reviews.open();
  const request = reviews.request!;
  const slow = deferred<AgentReview[]>();
  fetch.mockReturnValueOnce(slow.promise).mockResolvedValue([profile]);
  const stale = reviews.refresh();

  reviews.configure(false);
  expect(reviews.list).toEqual([]);
  expect(reviews.request).toBeUndefined();
  await reviews.configure(true);
  slow.resolve([read]);
  await stale;
  expect(reviews.list).toEqual([profile]);
  await reviews.decide(request, true);
  expect(submit).not.toHaveBeenCalled();
});

test("a settings form and an agent review cannot be opened over each other", async () => {
  const { reviews } = setup(read);
  const ws = new Workspace();
  ws.ready = true;
  ws.reviews = reviews;
  await reviews.configure(true);

  ws.openSettings();
  ws.openAgentReviews();
  expect(ws.configuring).toBeDefined();
  expect(reviews.visible).toBe(false);

  ws.configuring = undefined;
  vi.stubGlobal("document", { querySelector: () => null });
  try {
    ws.openAgentReviews();
    ws.openSettings();
    expect(reviews.visible).toBe(true);
    expect(ws.configuring).toBeUndefined();
  } finally {
    vi.unstubAllGlobals();
  }
});

test("values quote and escape whitespace and formatting controls without dropping characters", () => {
  expect(reviewValue(fixture.unsafe.input)).toBe(fixture.unsafe.escaped);
  expect(JSON.parse(fixture.unsafe.escaped)).toBe(fixture.unsafe.input);
});

test("a failed read clears the preview without expiring it, and retry permits explicit review", async () => {
  const { reviews, fetch, submit } = setup(read);
  await reviews.configure(true);
  reviews.open();
  fetch.mockRejectedValueOnce(new Error());
  await reviews.refresh();

  expect(reviews.failed).toBe(true);
  expect(reviews.list).toEqual([]);
  expect(reviews.request).toBeUndefined();
  expect(reviews.outcome).toBeUndefined();
  await reviews.refresh();
  expect(reviews.failed).toBe(false);
  expect(reviews.request).toBeUndefined();
  reviews.select(read.id);
  expect(reviews.request).toEqual(read);
  expect(submit).not.toHaveBeenCalled();
});

test("disconnect reports unavailability and reconnect allows the same request to be reviewed", async () => {
  const { reviews, submit } = setup(read);
  await reviews.configure(true);
  reviews.open();

  reviews.configure(false);
  expect(reviews.list).toEqual([]);
  expect(reviews.request).toBeUndefined();
  expect(reviews.outcome).toBeUndefined();
  expect(reviews.failed).toBe(true);
  await reviews.configure(true);
  expect(reviews.request).toBeUndefined();
  reviews.select(read.id);
  expect(reviews.request).toEqual(read);
  expect(submit).not.toHaveBeenCalled();
});

test.each([
  { request: read, approve: true, late: "allowed", outcome: "unknownRead" },
  { request: profile, approve: true, late: "saved", outcome: "unknownWrite" },
  { request: setting, approve: false, late: "refused", outcome: "unknownDeny" },
])("a disconnect immediately reports $outcome and a late $late cannot clear the reloaded selection", async (
  { request, approve, late, outcome },
) => {
  const { reviews, fetch, submit } = setup(request);
  const result = deferred<unknown>();
  submit.mockReturnValueOnce(result.promise);
  await reviews.configure(true);
  reviews.open();
  const deciding = reviews.decide(reviews.request!, approve);

  reviews.configure(false);
  expect(reviews.outcome).toBe(outcome);
  expect(reviews.deciding).toBe(false);
  expect(reviews.request).toBeUndefined();
  const replacement = { ...request, id: "replacement" };
  fetch.mockResolvedValue([replacement]);
  await reviews.configure(true);
  expect(reviews.outcome).toBe(outcome);
  reviews.select(replacement.id);
  const current = reviews.request;
  result.resolve(late);
  await deciding;
  expect(reviews.request).toBe(current);
  expect(reviews.request).toEqual(replacement);
  expect(reviews.outcome).toBeUndefined();
  expect(submit).toHaveBeenCalledExactlyOnceWith(request.id, approve);
});

const icon: AgentReview = {
  ...read,
  preview: { type: "icon", name: "X", target: "group", before: null, after: 'glyph:["X","NF",-22,-6,88]' },
};

test("layout approval waits for pending edits and pulls the saved icon back", async () => {
  const sync = vi.fn<() => Promise<void>>().mockResolvedValue();
  const submit = vi.fn().mockResolvedValue("saved");
  const reviews = new AgentReviews(async () => [icon], submit, sync);
  await reviews.configure(true);
  reviews.open();
  await reviews.decide(reviews.request!, true);
  expect(sync).toHaveBeenCalledTimes(2);
  expect(sync.mock.invocationCallOrder[0]).toBeLessThan(submit.mock.invocationCallOrder[0]!);
  expect(sync.mock.invocationCallOrder[1]).toBeGreaterThan(submit.mock.invocationCallOrder[0]!);
  expect(reviews.outcome).toBe("saved");

  reviews.select(icon.id);
  sync.mockRejectedValueOnce(new Error());
  await reviews.decide(reviews.request!, true);
  expect(submit).toHaveBeenLastCalledWith(icon.id, false);
  expect(reviews.outcome).toBe("not_applied");
});

test("a proposal the renderer cannot display can only be denied", async () => {
  const { reviews, submit } = setup({
    ...icon, preview: { type: "icon", name: "X", target: "tab", before: null, after: "rgba:AA==" },
  });
  await reviews.configure(true);
  reviews.open();
  await reviews.decide(reviews.request!, true);
  expect(submit).not.toHaveBeenCalled();
  await reviews.decide(reviews.request!, false);
  expect(submit).toHaveBeenCalledExactlyOnceWith(icon.id, false);
});
