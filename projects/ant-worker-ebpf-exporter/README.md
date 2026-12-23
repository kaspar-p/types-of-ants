# ant-worker-ebpf-exporter

A wrapper for [ebpf_exporter](https://github.com/cloudflare/ebpf_exporter),
each host's kernel metrics that only eBPF can count, from programs in this
project: each is `<name>.bpf.c`, compiled to `<name>.bpf.o`, with `<name>.yaml`
saying how its maps become metrics, named `ebpf_exporter_*`.

- `slab`: allocations from the slab cache `/proc/slabinfo` calls `vmap_area`,
  by the kernel stack that allocates, and frees to it, by the stack that frees.
  SLUB merges caches of one object size into one named after the first, so the
  stacks tell apart what that line counts, like zswap's entries
  (`zswap_frontswap_store` allocates them, `zswap_free_entry` frees them): a
  kind allocated faster than it's freed is what the cache grows by. Objects
  that leave without that count, freed with `kfree`, by `kmem_cache_free`
  naming another cache, or allocated again with no free between, are
  `ebpf_exporter_slab_vmap_area_frees_uncounted_total`, by the function that
  allocated them and how.

Building compiles the programs with a clang that has a BPF target, like
Homebrew's LLVM (`brew install llvm`): Apple's clang has none.

There's a typesofants wrapper for the project because the deployment mechanism
is unique.
