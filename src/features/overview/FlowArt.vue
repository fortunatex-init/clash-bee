<template>
  <img class="flow-art" src="@/assets/ocean-routes.webp" alt="" draggable="false" />
</template>

<style scoped>
/* 点阵与航线使用本地透明图，随窗口裁切，保持地球比例并给左侧文字留出对比度。 */
.flow-art {
  position: absolute;
  right: 3.5%;
  width: 70%;
  height: 100%;
  object-fit: cover;
  object-position: 56% center;
  mask-image: linear-gradient(90deg, transparent, #000 42%, #000 94%, transparent);
  pointer-events: none;
  z-index: -1;
  transition: opacity 0.35s;
}
.dark .flow-art {
  opacity: 0.78;
}
.hero.offline .flow-art {
  opacity: 0.52;
  filter: saturate(0.34);
}
</style>
