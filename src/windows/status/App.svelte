<script lang="ts">
    import { emit, emitTo } from '@tauri-apps/api/event';
    import { invoke } from '@tauri-apps/api/core';
    import { Window } from '@tauri-apps/api/window';
    import { onMount, tick } from 'svelte';
    import { APP_EVENTS, type StatusActionPayload, type WindowReadyPayload } from '../../app/events';
    import type { StatusDisplayPayload, StatusType } from '../../domain/types';

    const RETRY_VISIBLE_AFTER_MS = 4000;

    const STATUS_COPY: Record<StatusType, { label: string; icon: string }> = {
        error: { label: 'Attention', icon: '!' },
        ok: { label: 'Ready', icon: '✓' },
        working: { label: 'Working', icon: '...' },
        info: { label: 'Notice', icon: 'i' }
    };

    let toastElement: HTMLDivElement | null = null;
    let currentPayload: StatusDisplayPayload = {
        message: '',
        type: 'info',
        autohide: true
    };
    let isVisible = false;
    let hideTimeout: number | null = null;
    let actionSent = false;
    let detailOpen = false;
    let elapsedSeconds = 0;
    let elapsedStartedAt = 0;
    let elapsedInterval: number | null = null;

    $: statusCopy = STATUS_COPY[currentPayload.type];
    $: hasActions = (currentPayload.actions?.length ?? 0) > 0;
    $: isWorking = currentPayload.type === 'working';
    $: isCancellable = Boolean(currentPayload.cancellable);
    $: isRetryable = currentPayload.retryRecordingId != null;
    $: hasDetail = Boolean(currentPayload.detail);
    $: hasControls = isCancellable || isRetryable || hasDetail;
    $: showRetry = isRetryable || (isCancellable && elapsedSeconds * 1000 >= RETRY_VISIBLE_AFTER_MS);

    async function display(payload: StatusDisplayPayload): Promise<void> {
        if (currentPayload.retryRecordingId !== payload.retryRecordingId) {
            recordingAction(APP_EVENTS.DICTATE_CANCEL);
        }
        const payloadHasActions = (payload.actions?.length ?? 0) > 0;
        if (isVisible && hasActions && !actionSent) {
            await sendAction('skip');
        }

        actionSent = false;
        detailOpen = false;
        currentPayload = {
            autohide: true,
            cancellable: false,
            ...payload
        };
        isVisible = true;

        if (currentPayload.type === 'working') {
            startElapsed();
        } else {
            stopElapsed();
        }

        await tick();
        await resizeWindow();

        if (hideTimeout !== null) {
            window.clearTimeout(hideTimeout);
        }

        if (currentPayload.autohide) {
            const delay = payloadHasActions ? 20000 : (currentPayload.type === 'error' ? 10000 : 1200);
            hideTimeout = window.setTimeout(async () => {
                if (payloadHasActions && !actionSent) {
                    await sendAction('skip');
                }
                await hide();
            }, delay);
        } else {
            hideTimeout = null;
        }
    }

    function startElapsed(): void {
        stopElapsed();
        elapsedStartedAt = Date.now();
        elapsedSeconds = 0;
        elapsedInterval = window.setInterval(() => {
            const nextSeconds = Math.floor((Date.now() - elapsedStartedAt) / 1000);
            const retryAppeared = Boolean(currentPayload.cancellable)
                && elapsedSeconds * 1000 < RETRY_VISIBLE_AFTER_MS
                && nextSeconds * 1000 >= RETRY_VISIBLE_AFTER_MS;
            elapsedSeconds = nextSeconds;
            if (retryAppeared) {
                void tick().then(() => resizeWindow());
            }
        }, 1000);
    }

    function stopElapsed(): void {
        if (elapsedInterval !== null) {
            window.clearInterval(elapsedInterval);
            elapsedInterval = null;
        }

        elapsedSeconds = 0;
        elapsedStartedAt = 0;
    }

    async function sendAction(action: StatusActionPayload['action']): Promise<void> {
        if (actionSent) {
            return;
        }

        actionSent = true;
        await emit(APP_EVENTS.STATUS_ACTION, { action });
    }

    async function handleAction(action: 'add' | 'skip'): Promise<void> {
        if (hideTimeout !== null) {
            window.clearTimeout(hideTimeout);
            hideTimeout = null;
        }

        await sendAction(action);
        await hide();
    }

    function recordingAction(event: typeof APP_EVENTS.DICTATE_RETRY | typeof APP_EVENTS.DICTATE_CANCEL): void {
        if (!isVisible || actionSent || currentPayload.retryRecordingId == null) {
            return;
        }
        actionSent = true;
        void emitTo({ kind: 'App' }, event, currentPayload.retryRecordingId);
    }

    async function handleCancel(): Promise<void> {
        if (isCancellable) {
            await emit(APP_EVENTS.STATUS_ACTION, { action: 'cancel' });
        }
        await hide();
    }

    async function handleRetry(): Promise<void> {
        if (isRetryable) {
            recordingAction(APP_EVENTS.DICTATE_RETRY);
            await hide();
            return;
        }

        await emit(APP_EVENTS.STATUS_ACTION, { action: 'retry' });
        startElapsed();
        await tick();
        await resizeWindow();
    }

    async function toggleDetail(): Promise<void> {
        detailOpen = !detailOpen;
        if (hideTimeout !== null) {
            window.clearTimeout(hideTimeout);
            hideTimeout = null;
        }

        await tick();
        await resizeWindow();
    }

    async function hide(): Promise<void> {
        recordingAction(APP_EVENTS.DICTATE_CANCEL);
        stopElapsed();
        if (hideTimeout !== null) {
            window.clearTimeout(hideTimeout);
            hideTimeout = null;
        }
        isVisible = false;
        await Window.getCurrent().hide();
    }

    async function resizeWindow(): Promise<void> {
        if (!toastElement) {
            return;
        }

        const rect = toastElement.getBoundingClientRect();
        await invoke('resize_status', { width: rect.width + 24, height: Math.ceil(rect.height) + 24 });
    }

    onMount(() => {
        let unlistenShow: (() => void) | undefined;
        let unlistenHide: (() => void) | undefined;

        void (async () => {
            unlistenShow = await Window.getCurrent().listen<StatusDisplayPayload>(APP_EVENTS.STATUS_SHOW, (event) => {
                void display(event.payload);
            });
            unlistenHide = await Window.getCurrent().listen(APP_EVENTS.STATUS_HIDE, () => {
                void hide();
            });

            const payload: WindowReadyPayload = { windowId: 'status' };
            await emit(APP_EVENTS.WINDOW_READY, payload);
        })();

        return () => {
            unlistenShow?.();
            unlistenHide?.();
            stopElapsed();

            if (hideTimeout !== null) {
                window.clearTimeout(hideTimeout);
            }
        };
    });
</script>

<div
    class={`status-toast ${isVisible ? `is-visible status-toast--${currentPayload.type}` : ''}`}
    bind:this={toastElement}
    role="status"
    aria-live="polite"
>
    <div class="status-icon" aria-hidden="true">
        {#if isWorking}<span class="spinner"></span>{:else}{statusCopy.icon}{/if}
    </div>
    <div class="status-content">
        <div class="status-heading">
            <strong>{statusCopy.label}</strong>
            {#if isWorking}<span>{elapsedSeconds}s</span>{/if}
        </div>
        <div class="status-message">{currentPayload.message}</div>
        {#if detailOpen && currentPayload.detail}
            <pre>{currentPayload.detail}</pre>
        {/if}
        {#if currentPayload.pairs?.length}
            <ul>
                {#each currentPayload.pairs as pair}
                    <li>{pair.from} → <strong>{pair.to}</strong></li>
                {/each}
            </ul>
        {/if}
        {#if hasControls || currentPayload.actions?.length}
            <div class="actions">
                {#if hasDetail}
                    <button aria-expanded={detailOpen} on:click={toggleDetail}>Details</button>
                {/if}
                {#if hasControls}
                    <button class="app-button" on:click={handleCancel}>
                        {isCancellable ? currentPayload.cancelLabel || 'Cancel' : 'Close'}
                    </button>
                {/if}
                {#if showRetry}
                    <button class="app-button app-button--primary" on:click={handleRetry}>Retry</button>
                {/if}
                {#each currentPayload.actions ?? [] as action}
                    <button class="app-button" class:app-button--primary={action.id === 'add'}
                        on:click={() => handleAction(action.id)}>{action.label}</button>
                {/each}
            </div>
        {/if}
    </div>
</div>
