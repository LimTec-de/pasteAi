<script lang="ts">
    import { invoke } from '@tauri-apps/api/core';
    import { emit, emitTo } from '@tauri-apps/api/event';
    import { Window } from '@tauri-apps/api/window';
    import { onMount, tick } from 'svelte';
    import { APP_EVENTS, type PromptOpenPayload, type WindowReadyPayload } from '../../app/events';
    import type { PromptChoice, PromptOption } from '../../domain/types';
    import WindowShell from '../../lib/ui/WindowShell.svelte';

    let pickerMode: PromptOpenPayload['mode'] = 'full';
    let allPrompts: PromptOption[] = [];
    let selectedPromptId: number | null = null;
    let extraInstruction = '';
    let extraInput: HTMLInputElement | null = null;
    $: selectedPrompt = allPrompts.find((prompt) => prompt.id === selectedPromptId) ?? allPrompts[0] ?? null;
    $: shellTitle = pickerMode === 'extra' && selectedPrompt ? selectedPrompt.title : 'Choose a prompt';
    $: shellEyebrow = pickerMode === 'extra' ? 'Extra instruction' : 'pasteAI';

    async function loadPrompts(payload: PromptOpenPayload): Promise<void> {
        allPrompts = payload.prompts;
        extraInstruction = '';
        pickerMode = payload.mode;

        const preferredId = payload.preselected?.id ?? payload.defaultPromptId;
        selectedPromptId = preferredId !== null && allPrompts.some((prompt) => prompt.id === preferredId)
            ? preferredId
            : allPrompts[0]?.id ?? null;

        await tick();
        extraInput?.focus();
    }

    $: if (selectedPromptId !== null) {
        void tick().then(() => document.querySelector('.prompt-item[aria-pressed=true]')?.scrollIntoView({ block: 'nearest' }));
    }

    async function hidePromptWindow(): Promise<void> {
        await Window.getCurrent().hide();
        await invoke('restore_frontmost_app').catch((error) => {
            console.warn('Could not restore frontmost app:', error);
        });
    }

    async function closePromptSelector(): Promise<void> {
        await emit(APP_EVENTS.PROMPT_CANCELLED);
        await hidePromptWindow();
    }

    async function confirmPrompt(prompt: PromptOption): Promise<void> {
        const payload: PromptChoice = {
            prompt,
            extraInstruction: extraInstruction.trim()
        };
        await emitTo({ kind: 'App' }, APP_EVENTS.PROMPT_SELECTED, payload);
        await hidePromptWindow();
    }

    function selectPrompt(prompt: PromptOption): void {
        selectedPromptId = prompt.id;
        extraInput?.focus();
    }

    function selectByOffset(offset: number): void {
        if (pickerMode !== 'full' || allPrompts.length === 0) {
            return;
        }

        const currentIndex = allPrompts.findIndex((prompt) => prompt.id === selectedPromptId);
        const nextIndex = currentIndex < 0
            ? 0
            : (currentIndex + offset + allPrompts.length) % allPrompts.length;
        selectedPromptId = allPrompts[nextIndex].id;
    }

    function handleWindowKeydown(event: KeyboardEvent): void {
        if (event.key === 'Escape') {
            event.preventDefault();
            void closePromptSelector();
            return;
        }

        if (pickerMode === 'full' && event.key === 'ArrowDown') {
            event.preventDefault();
            selectByOffset(1);
            return;
        }

        if (pickerMode === 'full' && event.key === 'ArrowUp') {
            event.preventDefault();
            selectByOffset(-1);
            return;
        }

        if (event.key === 'Enter' && selectedPrompt) {
            if (event.target instanceof HTMLButtonElement) {
                return;
            }

            event.preventDefault();
            void confirmPrompt(selectedPrompt);
        }
    }

    onMount(() => {
        let unlistenOpen: (() => void) | undefined;
        let unlistenCloseRequested: (() => void) | undefined;

        void (async () => {
            const currentWindow = Window.getCurrent();

            unlistenOpen = await currentWindow.listen<PromptOpenPayload>(APP_EVENTS.PROMPT_OPEN, async (event) => {
                await loadPrompts(event.payload);
            });
            unlistenCloseRequested = await currentWindow.onCloseRequested(async (event) => {
                event.preventDefault();
                await closePromptSelector();
            });

            const payload: WindowReadyPayload = { windowId: 'prompt' };
            await emit(APP_EVENTS.WINDOW_READY, payload);
        })();

        return () => {
            unlistenOpen?.();
            unlistenCloseRequested?.();
        };
    });
</script>

<svelte:window on:keydown={handleWindowKeydown} />

<WindowShell
    title={shellTitle}
    eyebrow={shellEyebrow}
    variant="focus"
    onClose={closePromptSelector}
>
    <main class="prompt-shell">
        {#if pickerMode === 'full'}
            <ul aria-label="Available prompts">
                {#each allPrompts as prompt (prompt.id)}
                    <li>
                        <button class="prompt-item" aria-pressed={prompt.id === selectedPromptId}
                            on:click={() => selectPrompt(prompt)}>
                            <span>{prompt.title}</span>
                            <small>{prompt.outputMode === 'clipboard' ? 'Clipboard' : 'Result window'}</small>
                        </button>
                    </li>
                {/each}
            </ul>
        {/if}
        <label>
            Additional instruction <span class="muted-copy">Optional</span>
            <input bind:this={extraInput} bind:value={extraInstruction} placeholder="Keep the reply short">
        </label>
        <div class="actions">
            {#if pickerMode === 'full'}<p>↑ ↓ Select · Esc Cancel</p>{/if}
            <button class="app-button" on:click={closePromptSelector}>Cancel</button>
            <button class="app-button app-button--primary" disabled={!selectedPrompt}
                on:click={() => selectedPrompt && confirmPrompt(selectedPrompt)}>Continue ↵</button>
        </div>
    </main>
</WindowShell>
