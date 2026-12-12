<script lang="ts">
    const paths = {
        copy: 'M6 16H5a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2h9a2 2 0 0 1 2 2v1 M10 9h9a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2h-9a2 2 0 0 1-2-2v-8a2 2 0 0 1 2-2Z',
        mic: 'M9 5a3 3 0 1 1 6 0v6a3 3 0 1 1-6 0V5Z M5 10v1a7 7 0 1 0 14 0v-1 M12 18v4 M9 22h6',
        book: 'M5 19V5a2.5 2.5 0 0 1 2.5-2.5H19v19H7.5a2.5 2.5 0 1 1 0-5H19 M9 7h6 M9 11h4',
        models: 'm12 2 9 5-9 5-9-5 9-5Z M3 12l9 5 9-5 M3 17l9 5 9-5',
        settings: 'M3 6h4m5 0h9M3 12h10m5 0h3M3 18h4m5 0h9 M7 6a2.5 2.5 0 1 0 5 0 2.5 2.5 0 1 0-5 0 M13 12a2.5 2.5 0 1 0 5 0 2.5 2.5 0 1 0-5 0 M7 18a2.5 2.5 0 1 0 5 0 2.5 2.5 0 1 0-5 0',
        help: 'M2 12a10 10 0 1 0 20 0 10 10 0 1 0-20 0 M9 9a3 3 0 1 1 5 2c-1 .9-2 1.2-2 2.5 M12 17v.1',
        audio: 'M3 10v4m4-8v12m5-15v18m5-14v10m4-7v4',
        edit: 'M4 16 17 3a1.5 1.5 0 0 1 2 0l2 2a1.5 1.5 0 0 1 0 2L8 20l-5 1 1-5Z M15 5l4 4',
        improve: 'M10 5C9 11 8 12 2 13c6 1 7 2 8 8 1-6 2-7 8-8-6-1-7-2-8-8Z M18 2v6 M15 5h6 M19 17v4 M17 19h4',
        output: 'M9 4H6a2 2 0 0 0-2 2v13a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V6a2 2 0 0 0-2-2h-3 M9 2h6v4H9Z M8 13l3 3 5-6',
        shield: 'M12 2 3.5 5.5V12c0 4 3.5 8 8.5 10 5-2 8.5-6 8.5-10V5.5L12 2Z M8 12l3 3 5-6',
        next: 'm9 6 6 6-6 6',
        jump: 'M6 18 18 6 M6 6h12v12',
        close: 'M6 6l12 12M6 18 18 6',
        check: 'M4 12l5 5L20 6',
        add: 'M5 12h14M12 5v14'
    };

    export let name: keyof typeof paths;
</script>

<svg width="17" height="17" viewBox="0 0 24 24" fill="none" stroke="currentColor"
    stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
    <path d={paths[name]} />
</svg>
