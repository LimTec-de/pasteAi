<script lang="ts">
    import { invoke } from '@tauri-apps/api/core';
    import { emitTo, listen, type UnlistenFn } from '@tauri-apps/api/event';
    import { Window } from '@tauri-apps/api/window';
    import { onMount } from 'svelte';
    import { APP_EVENTS } from '../../app/events';
    import type { DictateOutputMode } from '../../domain/types';
    import { dictateAudioGraph, MicrophoneCapture } from '../../features/live-transcription';
    import { formatAcceleratorForDisplay } from '../../platform/shortcut';
    import WindowShell from '../../lib/ui/WindowShell.svelte';

    interface Recording {
        id: number;
        engine: 'remote' | 'local' | 'apple';
        shortcut: string;
        microphoneId: string;
        outputMode: DictateOutputMode;
    }

    const app = { kind: 'App' } as const;
    const overlay = Window.getCurrent();
    let activeId: number | null = null;
    let capture: MicrophoneCapture | null = null;
    let outputMode: DictateOutputMode = 'insert';
    let phase: 'connecting' | 'recording' | 'converting' = 'connecting';
    let level = 0;
    let shortcutLabel = '';
    let latched = false;

    $: statusMessage = phase === 'connecting' ? 'Starting…' : phase === 'recording' ? 'Listening' : 'Transcribing…';
    $: actionLine = outputMode === 'clipboard' ? 'copy to clipboard' : 'insert and copy';
    $: meterClass = [
        phase === 'connecting' ? 'is-connecting' : '',
        phase === 'recording' && level > 0.06 ? 'is-receiving' : '',
        phase === 'converting' ? 'is-converting' : ''
    ].filter(Boolean).join(' ');

    function stop(): void {
        activeId = null;
        capture?.stop();
        capture = null;
        level = 0;
    }

    async function fail(id: number, error: unknown): Promise<void> {
        if (id !== activeId) {
            return;
        }

        stop();
        await emitTo(app, APP_EVENTS.DICTATE_COMMIT, {
            id,
            error: error instanceof Error ? error.message : String(error)
        });
    }

    async function start(options: Recording): Promise<void> {
        stop();
        activeId = options.id;
        outputMode = options.outputMode;
        shortcutLabel = formatAcceleratorForDisplay(options.shortcut);
        phase = 'connecting';
        latched = false;
        if (options.engine === 'apple') {
            return;
        }

        const mic = new MicrophoneCapture(
            options.engine === 'remote',
            (sample) => level = sample,
            (pcm, rate) => invoke('dictation_audio', pcm, {
                headers: { 'x-session-id': String(options.id), 'x-sample-rate': String(rate) }
            }),
            (error) => void fail(options.id, error)
        );
        capture = mic;
        try {
            await mic.start(options.microphoneId);
            if (capture === mic) {
                phase = 'recording';
            }
        } catch (error) {
            await fail(options.id, error);
        }
    }

    async function finish(id: number): Promise<void> {
        if (id !== activeId) {
            return;
        }

        phase = 'converting';
        const mic = capture;
        capture = null;
        if (mic) {
            await mic.finish();
            if (activeId === id) {
                await emitTo(app, APP_EVENTS.DICTATE_COMMIT, { id });
            }
        }
    }

    async function discard(): Promise<void> {
        if (activeId !== null && phase !== 'converting') {
            await emitTo(app, APP_EVENTS.DICTATE_CANCEL, activeId);
        }
    }

    function handleWindowKeydown(event: KeyboardEvent): void {
        if (event.key === 'Escape') {
            event.preventDefault();
            void discard();
        }
    }

    onMount(() => {
        void dictateAudioGraph.prewarm().catch((error) => console.error('Could not prepare microphone:', error));
        const subscriptions: Promise<UnlistenFn>[] = [
            overlay.listen<Recording>(APP_EVENTS.DICTATE_OPEN, ({ payload }) => void start(payload)),
            overlay.listen<number>(APP_EVENTS.DICTATE_READY, ({ payload }) => {
                if (activeId === payload) {
                    phase = 'recording';
                }
            }),
            overlay.listen<number>(APP_EVENTS.DICTATE_LATCH, ({ payload }) => {
                if (activeId === payload) {
                    latched = true;
                }
            }),
            overlay.listen<number>(APP_EVENTS.DICTATE_FINISH, ({ payload }) => void finish(payload)),
            overlay.listen<number>(APP_EVENTS.DICTATE_RETRY, ({ payload }) => {
                stop();
                activeId = payload;
                phase = 'converting';
            }),
            overlay.listen(APP_EVENTS.DICTATE_HIDE, stop),
            listen<{ level: number }>('apple-dictate-level', ({ payload }) => {
                if (activeId !== null) {
                    level = payload.level;
                }
            }),
            overlay.onCloseRequested((event) => {
                event.preventDefault();
                void discard();
            })
        ];
        void Promise.all(subscriptions).then(() => emitTo(app, APP_EVENTS.WINDOW_READY, { windowId: 'dictate' }));
        window.addEventListener('keydown', handleWindowKeydown);
        return () => {
            for (const subscription of subscriptions) {
                void subscription.then((unlisten) => unlisten());
            }
            window.removeEventListener('keydown', handleWindowKeydown);
            stop();
        };
    });
</script>

<WindowShell
    title="Dictate"
    eyebrow={outputMode === 'clipboard' ? 'Clipboard' : 'Insert and copy'}
    variant="focus"
    onClose={discard}
>
    <main class="window-page dictate-shell">
        <div class={`dictate-meter ${meterClass}`} aria-hidden="true">
            <span
                class="dictate-meter__pulse"
                style={phase === 'recording' ? `transform: scale(${0.65 + (level * 0.7)})` : ''}
            ></span>
            <span class="dictate-meter__ring"></span>
            <span class="dictate-meter__core"></span>
        </div>
        <p class="dictate-status" role="status">{statusMessage}</p>
        {#if phase !== 'converting'}
            <p class="dictate-hint">
                {#if latched}
                    Press {shortcutLabel} again or click Done to {actionLine}.
                {:else}
                    Release {shortcutLabel} to {actionLine}.
                {/if}
            </p>
            <div class="dictate-footer">
                <button class="app-button app-button--secondary" type="button" on:click={() => void discard()}>Discard</button>
                {#if latched}
                    <button class="app-button app-button--primary" type="button" on:click={() => void emitTo(app, APP_EVENTS.DICTATE_DONE, activeId)}>Done</button>
                {/if}
            </div>
        {/if}
    </main>
</WindowShell>
