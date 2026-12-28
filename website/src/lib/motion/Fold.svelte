<script lang="ts">
    let { mode }: { mode: string } = $props();
</script>

<svg viewBox="0 0 320 260" aria-hidden="true">
    {#if mode === 'raven'}
        <path fill="#747474" d="M113 124L198 26L173 117L145 147Z" />
        <path
            fill="#ededeb"
            d="M103 115L74 82L29 118L68 107L103 161L186 176L283 208L235 170L293 179L199 135Z"
        />
        <path fill="#505050" d="M29 118L74 82L68 107Z" />
        <path fill="#9b9b9a" d="M68 107L74 82L103 115L103 161Z" />
        <path fill="#151515" d="M66 96L76 94L72 100Z" />
        <path fill="#aaa" d="M103 161L199 135L283 208L186 176Z" />
        <path fill="#565656" d="M103 161L199 135L293 179L222 165Z" />
        <path fill="#f5f4ef" d="M99 123L273 28L180 154L103 161Z" />
        <path fill="#afafae" d="M103 161L273 28L180 154Z" />
        <path fill="#68e2fb" d="M103 161L202 124L180 154Z" />
    {:else}
        <path fill="#808080" d="M23 54L208 207L188 136Z" />
        <path fill="#414141" d="M23 54L208 207L244 138Z" />
        <path fill="#f2f1ec" d="M23 54L298 71L184 124Z" />
        <path fill="#aaa" d="M23 54L184 124L208 207Z" />
        <path fill="#68e2fb" d="M23 54L206 114L184 124Z" />
        <path fill="#d7d7d4" d="M23 54L286 169L132 194Z" />
        <path fill="#fff" d="M23 54L132 194L141 171Z" />
        <path d="M175 135l47 20m-59 -15 47 20m-58 -15 33 14" stroke="#797979" fill="none" />
    {/if}
</svg>

<style>
    svg {
        width: 100%;
        height: 100%;
    }
</style>
