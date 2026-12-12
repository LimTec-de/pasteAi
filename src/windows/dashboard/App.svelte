<script lang="ts">
    import { onMount } from 'svelte';
    import { getVersion } from '@tauri-apps/api/app';
    import { invoke } from '@tauri-apps/api/core';
    import { emit, listen, type UnlistenFn } from '@tauri-apps/api/event';
    import { Window } from '@tauri-apps/api/window';
    import { openUrl } from '@tauri-apps/plugin-opener';
    import { APP_EVENTS, type DashboardOpenPayload } from '../../app/events';
    import { SHELL_INSTALL_COMMANDS } from '../../config';
    import { formatAcceleratorForDisplay, isForbiddenDictateShortcut, keyboardEventToAccelerator } from '../../platform/shortcut';
    import { PromptRepository } from '../../domain/prompt-repository';
    import { SettingsRepository } from '../../domain/settings-repository';
    import { getAppleSpeechAvailability, getAppleTextAvailability, UNAVAILABLE_ON_MAC } from '../../domain/apple-system';
    import { getLocalSttStatus, type LocalSttStatus } from '../../domain/local-stt';
    import { getLocalLlmStatus, type LocalLlmStatus } from '../../domain/local-llm';
    import type { AppSettings, DashboardSection, PromptOption, ProviderId } from '../../domain/types';
    import Icon from '../../lib/ui/Icon.svelte';
    import Input from './Input.svelte';
    import Prompts from './Prompts.svelte';
    import Providers from './Providers.svelte';

    const repository = new SettingsRepository();
    const promptRepository = new PromptRepository();
    const copyShortcut = formatAcceleratorForDisplay('CommandOrControl+C');
    const textNames = { openai: 'OpenAI', pasteai: 'Self-hosted server', local: 'Qwen3', apple: 'Apple Intelligence' };
    const speechNames = { ...textNames, local: 'Parakeet', apple: 'Apple Speech' };
    const shells = ['bash', 'zsh'] as const;
    const links = [
        ['View on GitHub', 'https://github.com/LimTec-de/pasteAi'],
        ['Legal information', 'https://github.com/LimTec-de/pasteAi/blob/master/LEGAL.md'],
        ['Imprint', 'https://limtec.de/impressum'],
        ['OpenAI terms', 'https://openai.com/policies/terms-of-use'],
        ['Parakeet · CC BY 4.0', 'https://huggingface.co/nvidia/parakeet-tdt-0.6b-v3'],
        ['Qwen3 · Apache 2.0', 'https://huggingface.co/Qwen/Qwen3-4B-Instruct-2507']
    ];

    let page: DashboardSection = 'welcome';
    let content: HTMLElement;
    let settings: AppSettings;
    let prompts: PromptOption[] = [];
    let appleText = UNAVAILABLE_ON_MAC;
    let appleSpeech = UNAVAILABLE_ON_MAC;
    let localText: LocalLlmStatus;
    let localSpeech: LocalSttStatus;
    let recording = false;
    let error = '';
    let autostart: boolean | undefined;
    let version = '';
    let checking = false;
    let copied = '';
    let copiedTimer: number;

    $: text = settings?.llmType;
    $: speech = settings?.dictationProvider;
    $: cleanup = settings?.dictatePromptId != null;
    $: onlineAudio = speech === 'openai' || speech === 'pasteai';
    $: onlineText = text === 'openai' || text === 'pasteai';
    $: onlineCleanup = cleanup && onlineText;
    $: textProblem = setupNeeded(text, settings, localText, appleText.available, 'Qwen3');
    $: speechProblem = setupNeeded(speech, settings, localSpeech, appleSpeech.available, 'Parakeet');
    $: dictationProblem = speechProblem || (cleanup && textProblem ? textProblem + ' for cleanup' : '');
    $: selected = prompts.find((item) => item.id === settings?.defaultPromptId);
    $: ask = settings?.askEveryTime || !selected;
    $: shortcut = settings && formatAcceleratorForDisplay(settings.dictateShortcut);

    function setupNeeded(provider: ProviderId, current: AppSettings, model: LocalSttStatus | LocalLlmStatus, available: boolean, name: string): string {
        if (provider === 'openai' && !current.hasOpenaiKey) return 'Add your OpenAI key';
        if (provider === 'pasteai' && (!current.hasServerKey || !current.serverUrl)) return 'Connect your server';
        if (provider === 'local' && model?.phase === 'error') return 'Retry ' + name;
        if (provider === 'local' && model?.downloading) return 'View ' + name + ' download';
        if (provider === 'local' && !model?.installed) return 'Install ' + name;
        if (provider === 'apple' && !available) return 'Check Apple availability';
        return '';
    }

    function show(section: DashboardSection): void {
        page = section;
        recording = false;
        if (settings) error = '';
        content.scrollTop = 0;
        if (section === 'general') {
            void invoke<boolean>('autostart_enabled').then((enabled) => autostart = enabled).catch(report);
        }
    }

    function report(reason: unknown): void {
        error = String(reason);
        content.scrollTop = 0;
    }

    async function refresh(): Promise<void> {
        [settings, prompts] = await Promise.all([repository.getAll(), promptRepository.getAllPrompts()]);
    }

    async function update(values: Partial<AppSettings>): Promise<void> {
        error = '';
        try {
            await repository.update(values);
            settings = await repository.getAll();
        } catch (reason) {
            report(reason);
            settings = { ...settings };
        }
    }

    async function usePrompt(id: number): Promise<void> {
        await update({ defaultPromptId: id });
        if (!error) show('text');
    }

    async function toggleAutostart(): Promise<void> {
        try {
            autostart = await invoke<boolean>('toggle_autostart');
        } catch (reason) {
            report(reason);
            autostart = undefined;
        }
    }

    function recordShortcut(event: KeyboardEvent): void {
        if (!recording) return;
        event.preventDefault();
        event.stopPropagation();
        if (event.key === 'Escape') {
            recording = false;
            return;
        }
        const accelerator = keyboardEventToAccelerator(event);
        if (!accelerator) return;
        recording = false;
        if (isForbiddenDictateShortcut(accelerator)) {
            error = 'Add Shift or Alt to a Command or Control shortcut.';
            return;
        }
        void update({ dictateShortcut: accelerator });
    }

    async function refreshApple(): Promise<void> {
        [appleText, appleSpeech] = await Promise.all([getAppleTextAvailability(), getAppleSpeechAvailability()]);
    }

    async function checkUpdates(): Promise<void> {
        checking = true;
        error = '';
        try {
            await invoke('check_updates');
        } catch (reason) {
            report(reason);
        } finally {
            checking = false;
        }
    }

    async function copyCommand(shell: 'bash' | 'zsh'): Promise<void> {
        try {
            await invoke('copy_text', { text: SHELL_INSTALL_COMMANDS[shell] });
            copied = shell;
            window.clearTimeout(copiedTimer);
            copiedTimer = window.setTimeout(() => copied = '', 1500);
        } catch (reason) {
            report(reason);
        }
    }

    onMount(() => {
        const subscriptions: UnlistenFn[] = [];
        const current = Window.getCurrent();

        async function initialize(): Promise<void> {
            subscriptions.push(
                await current.listen<DashboardOpenPayload>(APP_EVENTS.DASHBOARD_OPEN, ({ payload }) => show(payload.section)),
                await current.listen(APP_EVENTS.SETTINGS_CHANGED, () => repository.getAll().then((value) => settings = value).catch(report)),
                await current.listen(APP_EVENTS.PROMPTS_CHANGED, () => refresh().catch(report)),
                await listen<LocalSttStatus>('local-stt-status', ({ payload }) => localSpeech = payload),
                await listen<LocalLlmStatus>('local-llm-status', ({ payload }) => localText = payload),
                await current.onFocusChanged(({ payload }) => {
                    if (payload) void refreshApple().catch(report);
                    else recording = false;
                })
            );
            await emit(APP_EVENTS.WINDOW_READY, { windowId: 'dashboard' });
            await refresh();
            await Promise.all([
                refreshApple(),
                getLocalSttStatus().then((value) => localSpeech = value),
                getLocalLlmStatus().then((value) => localText = value),
                getVersion().then((value) => version = value)
            ]);
        }

        void initialize().catch(report);
        window.addEventListener('keydown', recordShortcut, true);
        return () => {
            window.removeEventListener('keydown', recordShortcut, true);
            subscriptions.forEach((unsubscribe) => unsubscribe());
            window.clearTimeout(copiedTimer);
        };
    });
</script>

<div class="dashboard">
    <nav aria-label="Settings">
        <h2>Tasks</h2>
        <button aria-current={page === 'text' ? 'page' : undefined} on:click={() => show('text')}>
            <Icon name="copy" />Improve text
        </button>
        <button aria-current={page === 'dictation' ? 'page' : undefined} on:click={() => show('dictation')}>
            <Icon name="mic" />Dictation
        </button>
        <h2>Settings</h2>
        <button aria-current={page === 'prompts' ? 'page' : undefined} on:click={() => show('prompts')}>
            <Icon name="book" />Prompts
        </button>
        <button aria-current={page === 'providers' ? 'page' : undefined} on:click={() => show('providers')}>
            <Icon name="models" />Keys &amp; models
        </button>
        <button aria-current={['general', 'about', 'shell'].includes(page) ? 'page' : undefined} on:click={() => show('general')}>
            <Icon name="settings" />General
        </button>
        <button class="help" aria-current={page === 'welcome' ? 'page' : undefined} on:click={() => show('welcome')}>
            <Icon name="help" />Help
        </button>
    </nav>

    <main bind:this={content}>
        <section>
            {#if error}<p class="error" role="alert">{error}</p>{/if}
            {#if !settings}
                {#if !error}<p role="status">Loading settings…</p>{/if}
            {:else if page === 'dictation'}
                <div class="heading">
                    <h1>Dictation</h1>
                    <button class="key" aria-label="Change dictation shortcut" aria-pressed={recording}
                        on:click={() => recording = !recording}>{recording ? 'Press a shortcut…' : shortcut}<Icon name="edit" /></button>
                </div>
                {#if recording}
                    <p role="status">Use Alt or Command/Control with Shift and a key. Press Esc to cancel.</p>
                {:else}
                    <p>Hold to speak, then release. Tap once for hands-free recording and again to finish.</p>
                {/if}

                <div class="flow">
                    <label class="row">
                        <span class="step"><Icon name="audio" /></span>
                        <span>Speech recognition<small>{speech === 'pasteai' ? 'Audio goes through your server to OpenAI · up to 10 minutes' : onlineAudio ? 'Audio goes to OpenAI' : 'Audio stays on this device'}</small></span>
                        <select aria-label="Speech recognition" value={speech} on:change={(event) => {
                            const provider = event.currentTarget.value as ProviderId;
                            const switchDevices = (speech === 'apple') !== (provider === 'apple');
                            void update({ dictationProvider: provider, ...(switchDevices && { dictateMicrophoneId: '' }) });
                        }}>
                            <option value="openai">OpenAI</option>
                            <option value="pasteai">Self-hosted server</option>
                            <option value="local">Parakeet</option>
                            {#if appleSpeech.reasonCode !== 'notMac' || speech === 'apple'}
                                <option value="apple" disabled={!appleSpeech.available}>Apple Speech</option>
                            {/if}
                        </select>
                    </label>
                    <label class="row">
                        <span class="step"><Icon name="improve" /></span>
                        <span>Cleanup<small>{cleanup ? textNames[text] + (onlineText ? ' · online' : ' · on device') : 'Local replacements only'}</small></span>
                        <select aria-label="Cleanup" value={settings.dictatePromptId == null ? '' : String(settings.dictatePromptId)}
                            on:change={(event) => update({ dictatePromptId: event.currentTarget.value ? Number(event.currentTarget.value) : null })}>
                            <option value="">No cleanup</option>
                            {#each prompts as prompt}
                                <option value={String(prompt.id)}>{prompt.title}</option>
                            {/each}
                        </select>
                    </label>
                    <label class="row">
                        <span class="step"><Icon name="output" /></span>
                        <span>Output<small>{settings.dictateOutputMode === 'insert' ? 'At the cursor in your app' : 'To the clipboard'}</small></span>
                        <select aria-label="Output" value={settings.dictateOutputMode}
                            on:change={(event) => update({ dictateOutputMode: event.currentTarget.value as AppSettings['dictateOutputMode'] })}>
                            <option value="insert">Insert &amp; copy</option>
                            <option value="clipboard">Copy only</option>
                        </select>
                    </label>
                </div>

                <div class="privacy" class:local={!onlineAudio && !onlineCleanup} aria-live="polite">
                    <Icon name="shield" />
                    <div>
                        <strong>{onlineAudio ? 'Online speech recognition' : onlineCleanup ? 'Local audio, online cleanup' : 'Dictation stays on this device'}</strong>
                        <small>
                            {#if speech === 'pasteai'}
                                Your server forwards the recording and dictionary hints to OpenAI.
                            {:else if onlineAudio}
                                OpenAI receives the recording and dictionary hints.
                            {/if}
                            {#if onlineCleanup}
                                {text === 'pasteai' ? 'Your server forwards the transcript and dictionary hints to OpenAI.' : 'OpenAI receives the transcript and dictionary hints for cleanup.'}
                            {:else if cleanup}
                                {textNames[text]} edits the transcript on this device.
                            {:else}
                                No text is sent for cleanup.
                            {/if}
                        </small>
                    </div>
                    {#if cleanup}<button class="link" on:click={() => show('text')}>Text provider<Icon name="jump" /></button>{/if}
                </div>
                {#if dictationProblem}
                    <button class="setup" on:click={() => show('providers')}>{dictationProblem}<Icon name="next" /></button>
                {/if}
                {#key speech === 'apple'}
                    <Input {settings} {update} />
                {/key}

            {:else if page === 'text'}
                <div class="heading"><h1>Improve text</h1><span class="key">3 × {copyShortcut}</span></div>
                <p>Select text in any app and copy the same selection three times in a row.</p>
                <h2>Processing</h2>
                <div class="box">
                    <label class="row">
                        <span>Text provider<small>Also used for dictation cleanup.</small></span>
                        <select aria-label="Text provider" value={text} on:change={(event) => update({ llmType: event.currentTarget.value as ProviderId })}>
                            <option value="openai">OpenAI</option>
                            <option value="pasteai">Self-hosted server</option>
                            <option value="local">Qwen3</option>
                            {#if appleText.reasonCode !== 'notMac' || text === 'apple'}
                                <option value="apple" disabled={!appleText.available}>Apple Intelligence</option>
                            {/if}
                        </select>
                    </label>
                    <label class="row">
                        <span>Keep formatting<small>Preserve HTML in clipboard output, including links, styles and tables.</small></span>
                        <input type="checkbox" role="switch" checked={settings.improveHtml} on:change={(event) => update({ improveHtml: event.currentTarget.checked })}>
                    </label>
                </div>
                <div class="privacy" class:local={!onlineText}>
                    <Icon name="shield" />
                    <div>
                        <strong>{onlineText ? 'Online editing' : 'Text stays on this device'}</strong>
                        <small>{text === 'pasteai' ? 'Your server forwards text and instructions to OpenAI.' : onlineText ? 'OpenAI receives the text and instructions.' : textNames[text] + ' handles rewriting locally.'}</small>
                    </div>
                </div>
                {#if textProblem}
                    <button class="setup" on:click={() => show('providers')}>{textProblem}<Icon name="next" /></button>
                {/if}
                <h2>Prompt selection</h2>
                <div class="box">
                    <label class="row">
                        <span>Ask every time<small>
                            {#if !selected}Select a prompt below to enable automatic rewriting.
                            {:else if ask}Choose a prompt and add an optional instruction before each rewrite.
                            {:else if selected.askForContext}Only ask for an extra instruction.
                            {:else}Apply the default prompt immediately.{/if}
                        </small></span>
                        <input type="checkbox" role="switch" checked={ask} disabled={!selected}
                            on:change={(event) => update({ askEveryTime: event.currentTarget.checked })}>
                    </label>
                    <label class="row">
                        {ask ? 'Preselected prompt' : 'Default prompt'}
                        <select value={selected ? String(selected.id) : ''} on:change={(event) => update({ defaultPromptId: Number(event.currentTarget.value) })}>
                            {#if !selected}<option value="" disabled>Choose a prompt…</option>{/if}
                            {#each prompts as prompt}
                                <option value={String(prompt.id)}>{prompt.title}</option>
                            {/each}
                        </select>
                    </label>
                    <button class="row" on:click={() => show('prompts')}>Manage prompts<Icon name="next" /></button>
                </div>
                <h2>Quick access</h2>
                <p>Copy once with <code>pasteai:</code> before the text, or use an identifier like <code>pasteai:grammar:</code> to run a specific prompt directly.</p>

            {:else if page === 'prompts'}
                <Prompts {settings} {prompts} repository={promptRepository} {refresh} {usePrompt} />
            {:else if page === 'providers'}
                <Providers {settings} {repository} {refresh} {appleText} {appleSpeech} {localText} {localSpeech} />
            {:else if page === 'general'}
                <h1>General</h1>
                <p>Startup, integrations and software updates.</p>
                <h2>Startup</h2>
                <div class="box">
                    <label class="row">Launch at login
                        <input type="checkbox" role="switch" disabled={autostart === undefined} checked={autostart} on:change={toggleAutostart}>
                    </label>
                    <label class="row">Show the welcome guide at startup
                        <input type="checkbox" role="switch" checked={settings.showStart} on:change={(event) => update({ showStart: event.currentTarget.checked })}>
                    </label>
                </div>
                <h2>Integration</h2>
                <div class="box">
                    <button class="row" on:click={() => show('shell')}><span>Set up shell integration<small>Turn a description into a command for bash or zsh.</small></span><Icon name="next" /></button>
                </div>
                <h2>Application</h2>
                <div class="box">
                    <div class="row">
                        <span>Updates<small>pasteAI checks for updates at startup.</small></span>
                        <button class="app-button" disabled={checking} on:click={checkUpdates}>{checking ? 'Checking…' : 'Check for updates'}</button>
                    </div>
                    <button class="row" on:click={() => show('about')}>About pasteAI<span class="muted-copy">{version}</span><Icon name="next" /></button>
                </div>

            {:else if page === 'shell'}
                <button class="back" on:click={() => show('general')}><Icon name="next" />General</button>
                <h1>Shell integration</h1>
                <p>Run <code>p</code> followed by a request, such as <code>p list files by size</code>. The helper copies your request with the <code>pasteai:shell:</code> prefix. Review the generated command before running it.</p>
                <h2>Install the helper</h2>
                <p>Paste one command into your terminal to append the helper to your shell configuration and reload it.</p>
                {#each shells as shell}
                    <div class="box">
                        <div class="row">
                            {shell}
                            <button class="app-button" on:click={() => copyCommand(shell)}><Icon name="copy" />{copied === shell ? 'Copied' : 'Copy'}</button>
                        </div>
                        <pre class="inside">{SHELL_INSTALL_COMMANDS[shell]}</pre>
                    </div>
                {/each}
                <p>Your terminal must allow OSC 52 clipboard writes. In iTerm2, enable clipboard access. In tmux, enable <code>set -g set-clipboard on</code>.</p>

            {:else if page === 'about'}
                <button class="back" on:click={() => show('general')}><Icon name="next" />General</button>
                <h1>About pasteAI</h1>
                <p>Version {version}</p>
                <h2>Project &amp; licenses</h2>
                <div class="box">
                    {#each links as [label, url]}
                        <button class="row" on:click={() => openUrl(url).catch(report)}>{label}<Icon name="jump" /></button>
                    {/each}
                </div>

            {:else}
                <h1>Welcome to pasteAI</h1>
                <p>Improve copied text or dictate into any app. Each task has its own setup.</p>
                <h2>Get started</h2>
                <div class="box">
                    <button class="row task" on:click={() => show('text')}>
                        <span class="step"><Icon name="copy" /></span>
                        <span>Improve text<small>Select text, press {copyShortcut} three times, then paste the result.</small>
                            <small class:success={!textProblem}>{textProblem || textNames[text] + ' configured'}</small>
                        </span>
                        <Icon name="next" />
                    </button>
                    <button class="row task" on:click={() => show('dictation')}>
                        <span class="step"><Icon name="mic" /></span>
                        <span>Dictation<small>Hold {shortcut} and speak when recording starts. Release to finish or tap once to record hands-free.</small>
                            <small class:success={!dictationProblem}>{dictationProblem || speechNames[speech] + ' configured'}</small>
                        </span>
                        <Icon name="next" />
                    </button>
                </div>
                <h2>Choose where your data goes</h2>
                <p>Use your own OpenAI key, connect a self-hosted pasteAI server or install models on this device. To keep dictation local, choose on-device speech recognition and either local cleanup or no cleanup.</p>
                <div class="box">
                    <button class="row" on:click={() => show('providers')}>Keys &amp; models<Icon name="next" /></button>
                    <button class="row" on:click={() => show('general')}>Shell, updates &amp; app info<Icon name="next" /></button>
                    <label class="row">Show this guide at startup
                        <input type="checkbox" role="switch" checked={settings.showStart} on:change={(event) => update({ showStart: event.currentTarget.checked })}>
                    </label>
                </div>
            {/if}
        </section>
    </main>
</div>
