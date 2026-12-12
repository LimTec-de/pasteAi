<script lang="ts">
    import type { PromptRepository } from '../../domain/prompt-repository';
    import type { AppSettings, PromptOption, PromptOutputMode } from '../../domain/types';
    import Icon from '../../lib/ui/Icon.svelte';

    export let repository: PromptRepository;
    export let prompts: PromptOption[];
    export let settings: AppSettings;
    export let refresh: () => Promise<void>;
    export let usePrompt: (id: number) => void;

    let selectedId = settings.defaultPromptId ?? prompts[0]?.id;
    let creating = false;
    let title = '';
    let identifier = '';
    let instruction = '';
    let destination: PromptOutputMode = 'clipboard';
    let ask = false;
    let error = '';
    let saving = false;
    let removing = false;

    $: selected = creating ? undefined : prompts.find((item) => item.id === selectedId);
    $: builtIn = selected && selected.id < 1000;
    function edit(prompt?: PromptOption): void {
        title = prompt?.title ?? '';
        identifier = prompt?.identifier ?? '';
        instruction = prompt?.prompt ?? '';
        destination = prompt?.outputMode ?? 'clipboard';
        ask = prompt?.askForContext ?? false;
        error = '';
        removing = false;
    }
    $: edit(selected);
    $: dirty = !selected || title !== selected.title || identifier !== selected.identifier
        || instruction !== selected.prompt || ask !== selected.askForContext || destination !== selected.outputMode;

    async function save(): Promise<void> {
        saving = true;
        error = '';
        try {
            selectedId = await repository.savePrompt({
                title: title.trim(),
                identifier: identifier.trim(),
                prompt: instruction.trim(),
                outputMode: destination,
                askForContext: ask
            }, selected?.id);
            creating = false;
            await refresh();
        } catch (reason) {
            error = String(reason);
        } finally {
            saving = false;
        }
    }

    async function remove(): Promise<void> {
        saving = true;
        try {
            await repository.deletePrompt(selectedId);
            selectedId = prompts[0].id;
            await refresh();
        } catch (reason) {
            error = String(reason);
        } finally {
            saving = false;
        }
    }
</script>

<div class="heading">
    <h1>Prompts</h1>
    {#if !creating}
        <button class="app-button" on:click={() => creating = true} disabled={dirty || saving}><Icon name="add" />New prompt</button>
    {/if}
</div>
<p>Choose how to rewrite copied text. Dictation uses the same instructions with its own output settings.</p>
<h2>{creating ? 'New prompt' : builtIn ? 'Built-in prompt' : 'Custom prompt'}</h2>
<form on:submit|preventDefault={save}>
    <div class="box">
        {#if !creating}
            <label class="row">Prompt
                <select bind:value={selectedId} disabled={dirty || saving}>
                    {#each prompts as item}
                        <option value={item.id}>{item.title}</option>
                    {/each}
                </select>
            </label>
        {/if}
        <div class="inside">
            {#if builtIn && selected}
                <code>pasteai:{selected.identifier}:</code>
                <p class="instruction">{selected.prompt}</p>
            {:else}
                <label>Title<input bind:value={title} required placeholder="Reply to an email"></label>
                <label>Identifier<input bind:value={identifier} placeholder="Generated from the title if blank"></label>
                <small>Copy text beginning with <code>pasteai:{identifier.trim() || 'name'}:</code> to use this prompt.</small>
                <label>Instructions<textarea bind:value={instruction} required rows="4" placeholder="How should pasteAI rewrite the text?"></textarea></label>
            {/if}
        </div>
        <label class="row">
            <span>Ask for an extra instruction<small>When using this prompt directly as the default.</small></span>
            <input type="checkbox" role="switch" bind:checked={ask}>
        </label>
        <label class="row">Send rewritten text to
            <select bind:value={destination}>
                <option value="clipboard">Clipboard</option>
                <option value="window">Result window</option>
            </select>
        </label>
    </div>
    {#if error}<p class="error" role="alert">{error}</p>{/if}
    <div class="actions">
        {#if removing}
            <span>Delete “{title}”?</span>
            <button type="button" class="app-button" on:click={() => removing = false}>Keep</button>
            <button type="button" class="app-button error" disabled={saving} on:click={remove}>Delete prompt</button>
        {:else if dirty}
            <button type="button" class="app-button" disabled={saving} on:click={() => {
                creating = false;
                edit(selected);
            }}>Cancel</button>
            <button class="app-button app-button--primary" disabled={saving || !title.trim() || !instruction.trim()}>Save prompt</button>
        {:else if selected}
            {#if !builtIn}
                <button type="button" class="error" disabled={saving} on:click={() => removing = true}>Delete…</button>
            {/if}
            <button type="button" class="app-button" disabled={saving} on:click={() => usePrompt(selectedId)}>
                {settings.defaultPromptId === selectedId ? 'Text settings' : (settings.askEveryTime ? 'Preselect for text' : 'Use as default')}
                <Icon name="next" />
            </button>
        {/if}
    </div>
</form>
