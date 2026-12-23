<script lang="ts">
    import { onMount } from 'svelte';
    import { installSpeechLanguage, listAppleInputDevices, listSpeechLanguages, type AudioInputDevice } from '../../domain/apple-system';
    import { languageDisplayName, type AppSettings, type SpeechLanguageCatalog } from '../../domain/types';
    import Icon from '../../lib/ui/Icon.svelte';

    export let settings: AppSettings;
    export let update: (values: Partial<AppSettings>) => Promise<void>;

    let microphones: AudioInputDevice[] = [];
    let requesting = false;
    let microphoneError = '';
    let catalog: SpeechLanguageCatalog;
    let installing = '';
    let languageError = '';
    let word = '';
    let heard = '';
    let written = '';

    onMount(() => {
        void listSpeechLanguages().then((value) => catalog = value).catch((error) => languageError = String(error));
        const refresh = () => {
            if (microphones.length && settings.dictationProvider !== 'apple') {
                void listDevices();
            }
        };
        navigator.mediaDevices?.addEventListener('devicechange', refresh);
        return () => navigator.mediaDevices?.removeEventListener('devicechange', refresh);
    });

    async function listDevices(): Promise<void> {
        const devices = await navigator.mediaDevices.enumerateDevices();
        microphones = devices.filter((device) => device.kind === 'audioinput' && device.deviceId)
            .map((device) => ({ id: device.deviceId, label: device.label || 'Microphone' }));
    }

    async function findMicrophones(): Promise<void> {
        microphoneError = '';
        requesting = true;
        try {
            if (settings.dictationProvider === 'apple') {
                microphones = await listAppleInputDevices();
            } else {
                const stream = await navigator.mediaDevices.getUserMedia({ audio: true });
                stream.getTracks().forEach((track) => track.stop());
                await listDevices();
            }
            if (!microphones.length) microphoneError = 'No input devices found.';
        } catch (error) {
            microphoneError = String(error);
        } finally {
            requesting = false;
        }
    }

    async function changeLanguage(code: string): Promise<void> {
        if (!code) return;
        languageError = '';
        const known = settings.dictateDownloadedLanguages.includes(code);
        if (!known && settings.dictationProvider === 'apple') {
            installing = code;
            try {
                await installSpeechLanguage(code);
            } catch (error) {
                languageError = String(error);
                return;
            } finally {
                installing = '';
            }
        }
        const active = settings.dictateLanguages;
        const next = active.includes(code) ? active.filter((item) => item !== code)
            : active.length < catalog.maxActiveLanguages ? [...active, code] : active;
        await update({
            dictateLanguages: next,
            dictateDownloadedLanguages: known ? settings.dictateDownloadedLanguages : [...settings.dictateDownloadedLanguages, code]
        });
    }

    async function addWord(): Promise<void> {
        if (!word.trim()) return;
        await update({ dictateVocabulary: [...settings.dictateVocabulary, word.trim()] });
        word = '';
    }

    async function addRule(): Promise<void> {
        if (!heard.trim() || !written.trim()) return;
        const from = heard.trim();
        const others = settings.dictateReplacements.filter((rule) => rule.from.toLowerCase() !== from.toLowerCase());
        await update({ dictateReplacements: [...others, { id: crypto.randomUUID(), from, to: written.trim() }] });
        heard = '';
        written = '';
    }
</script>

<h2>Input</h2>
<div class="box">
    <div class="row">
        <label for="microphone">Microphone<small>Find devices to grant microphone access.</small></label>
        <div class="controls">
            <select id="microphone" value={settings.dictateMicrophoneId}
                on:change={(event) => update({ dictateMicrophoneId: event.currentTarget.value })}>
                <option value="">System default</option>
                {#if settings.dictateMicrophoneId && !microphones.some((item) => item.id === settings.dictateMicrophoneId)}
                    <option value={settings.dictateMicrophoneId}>{microphones.length ? 'Not connected, using system default' : 'Saved device'}</option>
                {/if}
                {#each microphones as device}
                    <option value={device.id}>{device.label}</option>
                {/each}
            </select>
            <button class="app-button" on:click={findMicrophones} disabled={requesting}>
                {requesting ? 'Checking…' : microphones.length ? 'Refresh' : 'Find devices'}
            </button>
        </div>
    </div>
    {#if microphoneError}<p class="row error" role="alert">{microphoneError}</p>{/if}
    {#if settings.dictationProvider === 'local'}
        <div class="row">Languages <span class="muted-copy">Detected by Parakeet</span></div>
    {:else if catalog}
        <details>
            <summary><span>Languages</span><span class="muted-copy">{settings.dictateLanguages.map(languageDisplayName).join(', ')}</span></summary>
            <div class="inside">
                <p>Keep at least one language active. You can use up to {catalog.maxActiveLanguages} at once.</p>
                <div class="controls">
                    {#each settings.dictateDownloadedLanguages as code}
                        {@const active = settings.dictateLanguages.includes(code)}
                        <button class="tag" aria-pressed={active} on:click={() => changeLanguage(code)}
                            disabled={!!installing || (active ? settings.dictateLanguages.length === 1 : settings.dictateLanguages.length >= catalog.maxActiveLanguages)}>
                            {#if active}<Icon name="check" />{/if}{languageDisplayName(code)}
                        </button>
                    {/each}
                    {#if installing}
                        <span role="status">Installing {languageDisplayName(installing)}…</span>
                    {:else if catalog.languages.some((item) => !settings.dictateDownloadedLanguages.includes(item.code))}
                        <select aria-label="Add language" on:change={(event) => {
                            void changeLanguage(event.currentTarget.value);
                            event.currentTarget.value = '';
                        }}>
                            <option value="">{settings.dictationProvider === 'apple' ? 'Download language…' : 'Add language…'}</option>
                            {#each catalog.languages as language}
                                {#if !settings.dictateDownloadedLanguages.includes(language.code)}
                                    <option value={language.code}>{language.label}</option>
                                {/if}
                            {/each}
                        </select>
                    {/if}
                </div>
                {#if languageError}<p class="error" role="alert">{languageError}</p>{/if}
            </div>
        </details>
    {:else if languageError}
        <p class="row error" role="alert">Could not load dictation languages. {languageError}</p>
    {/if}
    <details>
        <summary>Dictionary &amp; replacements</summary>
        <div class="inside">
            <strong>Preferred spellings</strong>
            <p>Names and terms help guide transcription and cleanup. Apple Speech and Parakeet use these only during cleanup.</p>
            <form class="controls" on:submit|preventDefault={addWord}>
                <input aria-label="Word or phrase" placeholder="Word or phrase" bind:value={word}>
                <button class="app-button" disabled={!word.trim()}>Add word</button>
            </form>
            {#if settings.dictateVocabulary.length}
                <div class="controls">
                    {#each settings.dictateVocabulary as item}
                        <button class="tag" aria-label={'Remove ' + item}
                            on:click={() => update({ dictateVocabulary: settings.dictateVocabulary.filter((entry) => entry !== item) })}>
                            {item}<Icon name="close" />
                        </button>
                    {/each}
                </div>
            {/if}
            <strong>Replacements</strong>
            <p>Always applied, even without cleanup. Copy a corrected dictation within five minutes to review suggested rules.</p>
            <form class="controls" on:submit|preventDefault={addRule}>
                <input aria-label="Heard" placeholder="Heard" bind:value={heard}>
                <span aria-hidden="true">→</span>
                <input aria-label="Write" placeholder="Write" bind:value={written}>
                <button class="app-button" disabled={!heard.trim() || !written.trim()}>Add rule</button>
            </form>
            {#each settings.dictateReplacements as rule}
                <div class="row">
                    <span>{rule.from} → <strong>{rule.to}</strong></span>
                    <button aria-label={'Remove ' + rule.from} on:click={() => update({
                        dictateReplacements: settings.dictateReplacements.filter((entry) => entry.id !== rule.id)
                    })}><Icon name="close" /></button>
                </div>
            {/each}
        </div>
    </details>
</div>
