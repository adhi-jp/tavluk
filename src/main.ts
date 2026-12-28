import { mount } from "svelte";
import "@xterm/xterm/css/xterm.css";
import "./app.css";
import App from "./App.svelte";
import { reloadKey } from "./lib/keys";
import { appFontFamilies, fontFamily, monospaceFontFamilies } from "./lib/settings";

const rootStyle = document.documentElement.style;
rootStyle.setProperty("--app-font", fontFamily(appFontFamilies));
rootStyle.setProperty("--monospace-font", fontFamily(monospaceFontFamilies));

window.addEventListener("keydown", event => {
  if (reloadKey(event)) event.preventDefault();
}, true);
window.addEventListener("dragover", event => event.preventDefault());
window.addEventListener("drop", event => event.preventDefault());
window.addEventListener("contextmenu", event => event.preventDefault());

mount(App, { target: document.getElementById("app")! });
