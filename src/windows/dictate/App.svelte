<script lang="ts">
    import { invoke } from '@tauri-apps/api/core';
    import { emitTo, listen, type UnlistenFn } from '@tauri-apps/api/event';
    import { Window } from '@tauri-apps/api/window';
    import { onMount } from 'svelte';
    import { APP_EVENTS } from '../../app/events';
    import { dictateAudioGraph, MicrophoneCapture } from '../../features/live-transcription';
    import Icon from '../../lib/ui/Icon.svelte';
    import SoundBlob from './SoundBlob.svelte';

    interface Recording {
        id: number;
        engine: 'remote' | 'local' | 'apple';
        microphoneId: string;
        microphoneMissing: boolean;
    }

    interface Improvement {
        id: number;
        original: string;
    }

    const RETRY_VISIBLE_AFTER_MS = 4000;
    const STATUS = {
        hidden: '',
        connecting: 'Starting…',
        recording: 'Listening',
        converting: 'Transcribing…',
        improving: 'Improving…',
        success: 'Done'
    };

    const app = { kind: 'App' } as const;
    const overlay = Window.getCurrent();
    let activeId: number | null = null;
    let capture: MicrophoneCapture | null = null;
    let phase: keyof typeof STATUS = 'hidden';
    let level = 0;
    let latched = false;
    let microphoneMissing = false;
    let original = '';
    let showRetry = false;
    let retryTimer = 0;

    function stop(): void {
        activeId = null;
        capture?.stop();
        capture = null;
        level = 0;
        latched = false;
        window.clearTimeout(retryTimer);
        phase = 'hidden';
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
        phase = 'connecting';
        microphoneMissing = options.microphoneMissing;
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
                microphoneMissing = mic.savedMicrophoneMissing;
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

    function improve(improvement: Improvement): void {
        stop();
        activeId = improvement.id;
        original = improvement.original;
        phase = 'improving';
        showRetry = false;
        retryTimer = window.setTimeout(() => showRetry = true, RETRY_VISIBLE_AFTER_MS);
    }

    function send(event: typeof APP_EVENTS.DICTATE_CANCEL | typeof APP_EVENTS.DICTATE_DONE | typeof APP_EVENTS.DICTATE_RETRY): void {
        void emitTo(app, event, activeId);
    }

    function discard(): void {
        if (phase === 'connecting' || phase === 'recording') {
            send(APP_EVENTS.DICTATE_CANCEL);
        }
    }

    function handleWindowKeydown(event: KeyboardEvent): void {
        if (event.key === 'Escape') {
            event.preventDefault();
            discard();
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
            overlay.listen<Improvement>(APP_EVENTS.DICTATE_IMPROVE, ({ payload }) => improve(payload)),
            overlay.listen(APP_EVENTS.DICTATE_SUCCESS, () => {
                stop();
                phase = 'success';
            }),
            overlay.listen(APP_EVENTS.DICTATE_HIDE, stop),
            listen<{ level: number }>('apple-dictate-level', ({ payload }) => {
                if (activeId !== null) {
                    level = payload.level;
                }
            }),
            overlay.onCloseRequested((event) => {
                event.preventDefault();
                discard();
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

<p class="status" role="status">{STATUS[phase]}</p>
<svg class="blob" viewBox="-60 -60 120 120" aria-hidden="true">
    {#if phase === 'connecting'}
        <g class="waiting"><circle r="18" fill-opacity=".3" /><circle r="8" /></g>
    {:else if phase === 'recording'}
        <SoundBlob {level} />
    {:else if phase === 'converting' || phase === 'improving'}
        <g class="working"><circle cy="-13" r="7" /><circle cx="11.3" cy="6.5" r="7" /><circle cx="-11.3" cy="6.5" r="7" /></g>
    {:else if phase === 'success'}
        <g class="success"><circle r="19" /><path d="M-8 0l5.5 5.5L8-5.5" /></g>
    {/if}
</svg>
{#if latched && (phase === 'connecting' || phase === 'recording')}
    <button class="app-button round discard" type="button" aria-label="Discard" on:click={discard}><Icon name="close" /></button>
    <button class="app-button round done" type="button" aria-label="Done" on:click={() => send(APP_EVENTS.DICTATE_DONE)}><Icon name="check" /></button>
{/if}
{#if phase === 'recording' && microphoneMissing}
    <p class="note">Using the system microphone</p>
{:else if phase === 'improving'}
    <div class="choices">
        <button class="app-button" type="button" on:click={() => send(APP_EVENTS.DICTATE_CANCEL)}>{original}</button>
        {#if showRetry}
            <button class="app-button" type="button" on:click={() => send(APP_EVENTS.DICTATE_RETRY)}>Retry</button>
        {/if}
    </div>
{/if}
