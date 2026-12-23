<script lang="ts">
    import { onMount } from 'svelte';

    export let level: number;

    const POINTS = 72;
    const LAYERS = [
        { radius: 26, swell: 20, wobble: 0.05, opacity: 0.2 },
        { radius: 22, swell: 13, wobble: 0.04, opacity: 0.35 },
        { radius: 18, swell: 6, wobble: 0.02, opacity: 1 }
    ];
    const still = window.matchMedia('(prefers-reduced-motion: reduce)').matches;
    let loudness = 0;
    let time = 0;

    $: outlines = LAYERS.map(({ radius, swell, wobble }, layer) => {
        const size = radius + (swell * loudness);
        const amplitude = wobble + (0.15 * loudness);
        const phase = layer * 2;
        const points = Array.from({ length: POINTS }, (_, index) => {
            const angle = (index / POINTS) * Math.PI * 2;
            const wave = (0.5 * Math.sin((3 * angle) + (time * 2.1) + phase))
                + (0.3 * Math.sin((5 * angle) - (time * 2.8) + phase))
                + (0.2 * Math.sin((2 * angle) + (time * 1.3) - phase));
            const distance = size * (1 + (amplitude * wave));
            return `${(Math.cos(angle) * distance).toFixed(1)} ${(Math.sin(angle) * distance).toFixed(1)}`;
        });
        return `M${points.join('L')}Z`;
    });

    onMount(() => {
        let previous = performance.now();
        let frame = requestAnimationFrame(function draw(now) {
            const elapsed = Math.max(0, now - previous) / 1000;
            previous = now;
            // Open quickly with each syllable and close more slowly.
            const target = Math.min(1, level * 1.6);
            loudness += (target - loudness) * (1 - Math.exp(-elapsed / (target > loudness ? 0.04 : 0.16)));
            if (!still) {
                time += elapsed;
            }
            frame = requestAnimationFrame(draw);
        });
        return () => cancelAnimationFrame(frame);
    });
</script>

<g>
    {#each outlines as outline, layer}
        <path d={outline} fill-opacity={LAYERS[layer].opacity} />
    {/each}
</g>
