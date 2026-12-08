This project is an experiment in building a Linux distribution using Rust. The idea is to write the entire desktop environment from scratch in Rust, including the display server and essential applications such as the file manager and terminal, while keeping external dependencies to a minimum.

Exceptions to this approach include components such as hardware drivers, which would be extremely difficult and time-consuming to rewrite while maintaining compatibility with a wide range of hardware. In short, rewriting these components simply isn't worth the effort.

Ultimately, our goal is to create a Linux distribution with as much code as possible written from scratch in Rust, while relying on as few external dependencies as possible.
