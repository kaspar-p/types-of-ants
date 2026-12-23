// What allocates from, and frees to, the slab cache /proc/slabinfo calls vmap_area, by kernel
// stack. SLUB merges caches of one object size and flags into one named after the first made, so
// that line can count other 64-byte caches' objects too, which only their stacks tell apart.
//
// Allocations and frees are counted by the allocation's stack: their difference is what each stack
// still holds, so a stack that leaks grows and one that churns doesn't. Linux 6.1's slab
// tracepoints hand over the cache itself, which is found by name on its first allocation and by its
// address after. They're raw tracepoints, whose arguments are untyped: a typed one, tp_btf, refuses
// to read the object's address, a void pointer.

#include <vmlinux.h>
#include <bpf/bpf_helpers.h>
#include <bpf/bpf_tracing.h>
#include <bpf/bpf_core_read.h>

#define MAX_STACK_DEPTH 20

// The frames above the allocation: this program's two, then the tracepoint's bpf_trace_run5,
// __bpf_trace_kmem_cache_alloc and __traceiter_kmem_cache_alloc, so the stack starts at
// kmem_cache_alloc*. Counted on Linux 6.11, whose tracepoints run programs as 6.1's do.
#define SKIP_FRAMES (5 & BPF_F_SKIP_FIELD_MASK)

// Distinct stacks: few callers allocate from one cache.
#define MAX_STACKS 1024

// Objects allocated and not yet freed, each remembered with its stack until it's freed. The least
// recently used is forgotten when it's full: by then, the objects a leak never frees.
#define MAX_LIVE 16384

static const char cache_name[] = "vmap_area";

struct stack_key {
    u64 kstack[MAX_STACK_DEPTH];
};

struct {
    __uint(type, BPF_MAP_TYPE_LRU_HASH);
    __uint(max_entries, MAX_STACKS);
    __type(key, struct stack_key);
    __type(value, u64);
} slab_vmap_area_allocations_total SEC(".maps");

struct {
    __uint(type, BPF_MAP_TYPE_LRU_HASH);
    __uint(max_entries, MAX_STACKS);
    __type(key, struct stack_key);
    __type(value, u64);
} slab_vmap_area_frees_total SEC(".maps");

struct {
    __uint(type, BPF_MAP_TYPE_LRU_HASH);
    __uint(max_entries, MAX_LIVE);
    __type(key, u64);
    __type(value, struct stack_key);
} live SEC(".maps");

// The cache's address, once an allocation named it.
static u64 cache;

static __always_inline void increment(void *map, struct stack_key *key)
{
    u64 one = 1, *count = bpf_map_lookup_elem(map, key);

    if (count) {
        __sync_fetch_and_add(count, 1);
    } else {
        bpf_map_update_elem(map, key, &one, BPF_NOEXIST);
    }
}

static __always_inline bool is_cache(struct kmem_cache *s)
{
    char name[sizeof(cache_name)];

    if (cache) {
        return (u64)s == cache;
    }
    if (bpf_probe_read_kernel_str(name, sizeof(name), BPF_CORE_READ(s, name)) != sizeof(name)) {
        return false;
    }
    for (int i = 0; i < sizeof(name); i++) {
        if (name[i] != cache_name[i]) {
            return false;
        }
    }
    cache = (u64)s;
    return true;
}

static __always_inline void count_free(const void *ptr)
{
    u64 address = (u64)ptr;
    struct stack_key *key = bpf_map_lookup_elem(&live, &address);

    if (!key) {
        return;
    }
    increment(&slab_vmap_area_frees_total, key);
    bpf_map_delete_elem(&live, &address);
}

SEC("raw_tp/kmem_cache_alloc")
int BPF_PROG(kmem_cache_alloc, unsigned long call_site, const void *ptr, struct kmem_cache *s, gfp_t gfp_flags,
             int node)
{
    struct stack_key key = {};
    u64 address = (u64)ptr;

    if (!ptr || !is_cache(s)) {
        return 0;
    }
    if (bpf_get_stack(ctx, &key.kstack, sizeof(key.kstack), SKIP_FRAMES) < 0) {
        return 0;
    }
    increment(&slab_vmap_area_allocations_total, &key);
    bpf_map_update_elem(&live, &address, &key, BPF_ANY);
    return 0;
}

SEC("raw_tp/kmem_cache_free")
int BPF_PROG(kmem_cache_free, unsigned long call_site, const void *ptr, const struct kmem_cache *s)
{
    if (!cache || (u64)s != cache) {
        return 0;
    }
    count_free(ptr);
    return 0;
}

// kfree() frees any slab object, a merged cache's too, without naming its cache.
SEC("raw_tp/kfree")
int BPF_PROG(kfree, unsigned long call_site, const void *ptr)
{
    if (!cache) {
        return 0;
    }
    count_free(ptr);
    return 0;
}

char LICENSE[] SEC("license") = "GPL";
