<script lang="ts">
    import type { SettingsRepository } from '../../domain/settings-repository';
    import type { AppSettings } from '../../domain/types';
    import type { AppleAvailability } from '../../domain/apple-system';
    import { installLocalLlm, type LocalLlmStatus } from '../../domain/local-llm';
    import { installLocalStt, type LocalSttStatus } from '../../domain/local-stt';

    export let settings: AppSettings;
    export let repository: SettingsRepository;
    export let refresh: () => Promise<void>;
    export let appleText: AppleAvailability;
    export let appleSpeech: AppleAvailability;
    export let localText: LocalLlmStatus;
    export let localSpeech: LocalSttStatus;

    let serverUrl = settings.serverUrl;
    let openaiOpen = !settings.hasOpenaiKey && (settings.llmType === 'openai' || settings.dictationProvider === 'openai');
    let serverOpen = !settings.hasServerKey && (settings.llmType === 'pasteai' || settings.dictationProvider === 'pasteai');
    let openaiKey = '';
    let serverKey = '';
    let useForText = false;
    let useForDictation = false;
    let saving = false;
    let error = '';
    let notice = '';

    $: firstConnection = !settings.hasOpenaiKey && !settings.hasServerKey;
    $: models = [
        { name: 'Parakeet', detail: 'Speech recognition · 487 MB download', status: localSpeech, download: installLocalStt },
        { name: 'Qwen3', detail: 'Text editing · 2.5 GB download · 4 GB RAM', status: localText, download: installLocalLlm }
    ];

    async function save(server: boolean, remove = false): Promise<void> {
        saving = true;
        error = '';
        notice = '';
        try {
            if (server) {
                const providers: Partial<AppSettings> = {};
                if (!remove && firstConnection) {
                    if (useForText && settings.llmType === 'openai') providers.llmType = 'pasteai';
                    if (useForDictation && settings.dictationProvider === 'openai') providers.dictationProvider = 'pasteai';
                }
                await repository.saveServer(remove ? '' : serverUrl.trim(), remove ? '' : serverKey.trim());
                serverKey = '';
                useForText = false;
                useForDictation = false;
                if (providers.llmType || providers.dictationProvider) await repository.update(providers);
            } else {
                await repository.saveOpenaiKey(remove ? '' : openaiKey.trim());
                openaiKey = '';
            }
            await refresh();
            if (server) {
                serverUrl = settings.serverUrl;
                serverOpen = remove;
                if (settings.llmType !== 'openai' && settings.dictationProvider !== 'openai') openaiOpen = false;
            } else {
                openaiOpen = remove;
            }
            notice = (server ? 'Server connection' : 'OpenAI key') + (remove ? ' removed.' : ' saved.');
        } catch (reason) {
            error = String(reason);
        } finally {
            saving = false;
        }
    }

    async function install(download: () => Promise<void>): Promise<void> {
        error = '';
        notice = '';
        try {
            await download();
        } catch (reason) {
            error = String(reason);
        }
    }
</script>

<svelte:document on:visibilitychange={() => {
    if (document.hidden) {
        openaiKey = '';
        serverKey = '';
    }
}} />

<h1>Keys &amp; models</h1>
<p>One key can cover both tasks. Your system may ask for permission the first time pasteAI uses a saved key after launch.</p>
<h2>Connections</h2>
<div class="box">
    <details bind:open={openaiOpen}>
        <summary>OpenAI<span class="muted-copy">{settings.hasOpenaiKey ? 'Key saved' : 'No key'}</span></summary>
        <form class="inside" on:submit|preventDefault={() => save(false)}>
            <label>OpenAI API key
                <input type="password" autocomplete="off" bind:value={openaiKey}
                    placeholder={settings.hasOpenaiKey ? 'Enter a replacement key' : 'Enter your API key'} required>
            </label>
            <div class="actions">
                {#if settings.hasOpenaiKey}
                    <button class="error" type="button" disabled={saving} on:click={() => save(false, true)}>Remove key</button>
                {/if}
                <button class="app-button" disabled={saving || !openaiKey.trim()}>Save key</button>
            </div>
        </form>
    </details>
    <details bind:open={serverOpen}>
        <summary>Self-hosted server<span class="muted-copy">{settings.hasServerKey ? 'Configured' : 'Not configured'}</span></summary>
        <form class="inside" on:submit|preventDefault={() => save(true)}>
            <p>Use a pasteAI server you trust. For text editing it forwards text and instructions to OpenAI. For dictation it forwards the recording and dictionary hints to OpenAI.</p>
            <label>Server URL<input type="url" autocomplete="off" placeholder="https://" bind:value={serverUrl} required></label>
            <label>Server key
                <input type="password" autocomplete="off" bind:value={serverKey} required
                    placeholder={settings.hasServerKey ? 'Re-enter the key to save changes' : 'Enter the server key'}>
            </label>
            {#if firstConnection && settings.llmType === 'openai'}
                <div class="row">
                    <label for="use-server-text">Use for text editing and dictation cleanup</label>
                    <input id="use-server-text" type="checkbox" role="switch" disabled={saving} bind:checked={useForText}>
                </div>
            {/if}
            {#if firstConnection && settings.dictationProvider === 'openai'}
                <div class="row">
                    <label for="use-server-speech">Use for dictation audio</label>
                    <input id="use-server-speech" type="checkbox" role="switch" disabled={saving} bind:checked={useForDictation}>
                </div>
            {/if}
            <div class="actions">
                {#if settings.hasServerKey}
                    <button class="error" type="button" disabled={saving} on:click={() => save(true, true)}>Remove server</button>
                {/if}
                <button class="app-button" disabled={saving || !serverKey.trim() || !serverUrl.trim()}>Save server</button>
            </div>
        </form>
    </details>
</div>
{#if notice}<p class="success" role="status">{notice}</p>{/if}
{#if error}<p class="error" role="alert">{error}</p>{/if}

<h2>On this device</h2>
<div class="box">
    {#each models as model}
        {@const status = model.status}
        <div class="row">
            <span>{model.name}<small>{model.detail}</small></span>
            {#if status?.phase === 'error'}
                <button class="app-button" on:click={() => install(model.download)}>Retry {model.name}</button>
            {:else if status?.downloading}
                <span class="muted-copy" role="status">
                    {#if status.phase === 'download' && status.total > 0}
                        Downloading {Math.min(100, Math.round(100 * status.bytes / status.total))}%
                    {:else}
                        {status.message}
                    {/if}
                </span>
            {:else if status?.installed}
                <span class="success">{status.loaded ? 'Loaded' : 'Installed'}</span>
            {:else}
                <button class="app-button" disabled={!status} on:click={() => install(model.download)}>Download {model.name}</button>
            {/if}
        </div>
        {#if status?.phase === 'error' && status.message !== error}
            <p class="error" role="alert">{status.message}</p>
        {/if}
    {/each}
    {#each [{ label: 'Apple Intelligence', availability: appleText }, { label: 'Apple Speech', availability: appleSpeech }] as { label, availability }}
        {#if availability.reasonCode !== 'notMac'}
            <div class="row">
                <span>{label}{#if !availability.available}<small>{availability.message}</small>{/if}</span>
                <span class:success={availability.available} class="muted-copy">{availability.available ? 'Available' : 'Unavailable'}</span>
            </div>
        {/if}
    {/each}
</div>
