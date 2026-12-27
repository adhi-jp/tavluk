import { matches, type Request } from "./search";

// A pattern can run for minutes. Here it stops neither the input nor the output of a tab.
self.onmessage = ({ data }: MessageEvent<Request>) => {
  const { tabs, source, flags, limit } = data;
  self.postMessage(tabs.map(lines => matches(lines, source, flags, limit)));
};
