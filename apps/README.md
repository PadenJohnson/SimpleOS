# Apps that run separately

Most of Solon's apps are part of the kernel. The ones here are programs of their own: the
kernel's application layer ([`src/user.rs`](../src/user.rs)) runs each in its own address
space, at the processor's lowest privilege (ring 3 on a PC, EL0 on ARM), and gives it turns.
Such an app can reach nothing but its own memory. What it wants from Solon (something drawn,
the next click or key, more memory) it asks for by a call, and Solon checks every one. If it
goes wrong, whatever way, only it is closed, and all its memory is back at once.

| Path | What it is |
|---|---|
| [`sdk/`](sdk) | `solon-app`, the library an app is built with: the calls into Solon, where a program starts, what a panic does, a heap, and `gfx`, `font` and `keys` with the names the built-in apps use (so a built-in app's source builds here as it is) |
| [`calculator/`](calculator) | The Calculator: `calculator.rs` as it was written for inside the kernel, and 36 lines round it |
| `app.ld` | Where a program sits in its own address space (from 4 MiB: code, then what it only reads, then what it writes) |
| `x86_64-solon-app.json` | The build target for PC apps: bare-metal x86-64 like the kernel's, but for an app's place in memory (ARM apps use Rust's own `aarch64-unknown-none`) |

The agreement between an app and the kernel (twelve calls, four events, six drawing steps,
and where an app's memory is) is one file, [`src/appabi.rs`](../src/appabi.rs), which both
sides compile.

Nothing here is built by hand: the kernel's `build.rs` builds this directory for the same
kind of computer and the kernel keeps the programs inside its own file, so there is still
one file to start. To build an app alone, from this directory: `cargo build --release`.

How the layer works, what was tried and what isn't done yet:
[docs/hardware.md](../docs/hardware.md), "Apps that run separately". Writing an app or
adding a call: [docs/development.md](../docs/development.md).
