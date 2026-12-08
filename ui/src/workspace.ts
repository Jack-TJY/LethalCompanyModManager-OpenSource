import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { computed, onMounted, onUnmounted, ref, shallowRef } from "vue";
import {
  cancelTask,
  createProfile,
  listProfiles,
  renameProfile,
  type Profile,
  type TaskFinished,
  type TaskProgress,
} from "./api/prototype";
import { steamErrorMessage } from "./api/steam";

type JobKind =
  | "install"
  | "launch"
  | "change"
  | "copy"
  | "migrate"
  | "localImport"
  | "shareImport"
  | "delete";
type Job = {
  id: string | null;
  kind: JobKind;
  title: string;
  progress: TaskProgress | null;
  destination?: string;
  retry?: () => void;
};

export function useWorkspace() {
  const profiles = ref<Profile[]>([]);
  const selected = ref("");
  const ready = ref(false);
  const editing = ref(false);
  const job = shallowRef<Job | null>(null);
  const notice = shallowRef<{
    message: string;
    error: boolean;
    retry?: () => void;
  } | null>(null);
  const modsKey = ref(0);
  const settingsKey = ref(0);
  const cleanup: UnlistenFn[] = [];
  let disposed = false;
  let listening = false;

  const profile = computed(() =>
    profiles.value.find((item) => item.id === selected.value),
  );
  const busy = computed(
    () => !ready.value || editing.value || job.value !== null,
  );

  function report(message: string, error = false, retry?: () => void) {
    notice.value = { message, error, retry };
  }

  function reportError(error: unknown, retry?: () => void) {
    report(steamErrorMessage(error), true, retry);
  }

  async function refresh(preferred?: string) {
    profiles.value = await listProfiles();
    const requested = preferred ?? selected.value;
    selected.value = profiles.value.some((item) => item.id === requested)
      ? requested
      : (profiles.value[0]?.id ?? "");
    modsKey.value++;
  }

  async function loadProfiles() {
    try {
      await refresh();
      ready.value = listening;
    } catch (error) {
      reportError(error, () => void loadProfiles());
    }
  }

  async function create(name: string) {
    editing.value = true;
    try {
      const created = await createProfile(name);
      await refresh(created.id);
      return created;
    } finally {
      editing.value = false;
    }
  }

  function accepts(taskId: string) {
    const active = job.value;
    return active && (active.id === null || active.id === taskId)
      ? active
      : null;
  }

  async function rename(id: string, name: string) {
    editing.value = true;
    try {
      await renameProfile(id, name);
      await refresh(id);
    } finally {
      editing.value = false;
    }
  }

  async function finish(result: TaskFinished) {
    const active = accepts(result.taskId);
    if (!active) return;
    job.value = { ...active, id: result.taskId, progress: null };
    try {
      if (result.state === "succeeded") {
        if (active.kind !== "launch") {
          await refresh(active.destination);
        }
        if (active.kind === "launch")
          report("游戏已退出，日志确认 BepInEx 已完成启动。");
        else report(active.title + "已完成。");
      } else {
        if (active.kind === "delete") await refresh();
        reportError(result.error, active.retry);
      }
    } catch (error) {
      reportError(error, () => void loadProfiles());
    } finally {
      if (active.kind === "launch") settingsKey.value++;
      job.value = null;
    }
  }

  async function run(
    kind: JobKind,
    title: string,
    action: () => Promise<string>,
    options: { destination?: string; retry?: () => void } = {},
  ) {
    if (busy.value) return;
    notice.value = null;
    const active = { id: null, kind, title, progress: null, ...options };
    job.value = active;
    try {
      const id = await action();
      if (job.value === active) job.value = { ...active, id };
    } catch (error) {
      if (job.value === active) {
        job.value = null;
        reportError(error, active.retry);
      }
    }
  }

  async function cancel() {
    if (!job.value?.id) return;
    try {
      await cancelTask(job.value.id);
    } catch (error) {
      reportError(error);
    }
  }

  onMounted(async () => {
    try {
      const progress = await listen<TaskProgress>(
        "task:progress",
        ({ payload }) => {
          const active = accepts(payload.taskId);
          if (active)
            job.value = { ...active, id: payload.taskId, progress: payload };
        },
      );
      if (disposed) {
        progress();
        return;
      }
      cleanup.push(progress);
      const finished = await listen<TaskFinished>(
        "task:finished",
        ({ payload }) => void finish(payload),
      );
      if (disposed) {
        finished();
        return;
      }
      cleanup.push(finished);
      listening = true;
      await loadProfiles();
    } catch (error) {
      reportError(error);
    }
  });
  onUnmounted(() => {
    disposed = true;
    cleanup.forEach((dispose) => dispose());
  });

  return {
    profiles,
    selected,
    ready,
    job,
    notice,
    modsKey,
    settingsKey,
    profile,
    busy,
    create,
    rename,
    loadProfiles,
    report,
    reportError,
    run,
    cancel,
  };
}

export type Workspace = ReturnType<typeof useWorkspace>;
