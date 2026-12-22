import { createApp, defineAsyncComponent } from "vue";
import App from "./App.vue";

const view = new URLSearchParams(window.location.search).get("view");
const root =
  view === "radar"
    ? defineAsyncComponent(() => import("./RadarWindow.vue"))
    : App;

createApp(root).mount("#app");
