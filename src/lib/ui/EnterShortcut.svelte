<script lang="ts">
  import Icon from './Icon.svelte'
  import { commandKeyLabel } from './shortcuts'

</script>

<kbd class="shortcut enter-shortcut" aria-hidden="true">
  {commandKeyLabel}<Icon name="enter" size={13} />
</kbd>

<style>
  .enter-shortcut { display: inline-flex; align-items: center; gap: 2px; }
</style>
