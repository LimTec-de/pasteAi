<script lang="ts">
    import Icon from './Icon.svelte';

    export let title: string;
    export let eyebrow: string;
    export let onClose: () => Promise<void> | void;
    export let variant: 'focus';
</script>

<div class="window-shell" class:focus={variant === 'focus'}>
    <header data-tauri-drag-region>
        <h1>{title}</h1>
        <span>{eyebrow}</span>
        <button type="button" aria-label="Close" on:click={onClose}><Icon name="close" /></button>
    </header>
    <slot />
</div>

<style>
    .window-shell {
        display: grid;
        grid-template-rows: auto minmax(0, 1fr);
        height: 100vh;
    }
    header {
        display: flex;
        align-items: center;
        gap: 10px;
        min-width: 0;
        padding: 11px 14px 11px 20px;
        cursor: move;
        border-bottom: 1px solid var(--color-border);
    }
    header > :not(button) { pointer-events: none; }
    h1 { font-size: 16px; font-weight: 630; letter-spacing: -.3px; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
    span { color: var(--color-muted); font-size: 12px; margin-left: auto; white-space: nowrap; }
    button { padding: 6px; color: var(--color-muted); }
</style>
