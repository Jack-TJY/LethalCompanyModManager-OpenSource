<script setup lang="ts">
import { onMounted, ref } from "vue";
import {
  readProtocolStatus,
  setProtocolEnabled,
  type ProtocolStatus,
} from "./api/protocol";
import { steamErrorMessage } from "./api/steam";

const status = ref<ProtocolStatus>();
const busy = ref(false);
const error = ref("");

async function update(enabled?: boolean) {
  if (busy.value) return;
  busy.value = true;
  error.value = "";
  try {
    status.value = await (enabled === undefined
      ? readProtocolStatus()
      : setProtocolEnabled(enabled));
  } catch (failure) {
    error.value = "网页关联操作失败。" + steamErrorMessage(failure);
  } finally {
    busy.value = false;
  }
}

onMounted(() => void update());
</script>

<template>
  <section
    v-if="status?.state !== 'unsupported'"
    aria-labelledby="protocol-title"
  >
    <h3 id="protocol-title">Thunderstore 网页唤起</h3>
    <p v-if="busy" class="muted" role="status">正在检查网页关联…</p>
    <p v-else-if="status?.state === 'active'" role="status">
      网页安装按钮会在当前管理器中打开安装预览。
    </p>
    <p v-else-if="status?.state === 'moved'" role="status">
      网页关联指向另一处管理器。更新关联后将使用当前目录。
    </p>
    <p v-else-if="status?.state === 'other'" role="status">
      {{
        status.handler
          ? "Windows 当前使用「" + status.handler + "」处理网页安装链接。"
          : "Windows 已有其他网页链接关联。"
      }}
      在「浏览模组」中粘贴 Thunderstore 详情链接也可以安装。
    </p>
    <p v-else-if="status?.state === 'off'" role="status">
      仅为当前 Windows 用户关联网页安装链接。点击 Install with App
      后须在管理器中确认安装。
    </p>
    <p v-if="error" class="error" role="alert">{{ error }}</p>
    <button
      v-if="status?.state === 'off' || status?.state === 'moved'"
      type="button"
      :disabled="busy"
      @click="update(true)"
    >
      {{ status.state === "moved" ? "更新网页关联" : "启用网页唤起" }}
    </button>
    <button
      v-if="status?.canDisable"
      type="button"
      :disabled="busy"
      @click="update(false)"
    >
      取消网页关联
    </button>
    <button
      v-if="error || status?.state === 'other'"
      type="button"
      :disabled="busy"
      @click="update()"
    >
      重新检查
    </button>
  </section>
</template>
