<script lang="ts">
import { ref } from "vue";
export const openDialogs = ref(0);
</script>

<script setup lang="ts">
import { onBeforeUnmount, onMounted, useId } from "vue";
import UiIcon from "./UiIcon.vue";

defineProps<{ title: string }>();
const emit = defineEmits<{ dismiss: [] }>();
const dialog = ref<HTMLDialogElement | null>(null);
const id = useId();
onMounted(() => {
  openDialogs.value++;
  dialog.value?.showModal();
});
onBeforeUnmount(() => {
  openDialogs.value--;
  dialog.value?.close();
});
</script>

<template>
  <dialog
    ref="dialog"
    class="app-dialog"
    :aria-labelledby="id"
    @cancel.prevent="emit('dismiss')"
  >
    <header class="dialog-header">
      <h2 :id="id">{{ title }}</h2>
      <button
        type="button"
        class="icon-button"
        :aria-label="'关闭' + title"
        @click="emit('dismiss')"
      >
        <UiIcon name="close" />
      </button>
    </header>
    <slot />
  </dialog>
</template>
