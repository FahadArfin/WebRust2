# Third-party runtime

The Windows Servo runtime comes from the Servo Project's unmodified v0.9.0 Windows x86-64 MSVC ZIP. `runtime.ps1` verifies its SHA-256 digest before staging `servoshell.exe`, its companion files, and the `resources` directory. [Official Servo v0.9.0 release](https://github.com/servo/servo/releases/tag/v0.9.0) · [Windows ZIP](https://github.com/servo/servo/releases/download/v0.9.0/servo-x86_64-windows-msvc.zip)

```text
138a9150ede0c7a0fd14c0fb2ba51742c02939d1a14600763a4fe58046722c57
```

Servo is licensed under the Mozilla Public License 2.0. The upstream ZIP includes dependency notices in `resources/resource_protocol/license.html.gz`. Keep those notices with any distributed copy of the runtime. The source corresponding to this binary is available from the upstream v0.9.0 tag. [Servo source](https://github.com/servo/servo/tree/v0.9.0) · [Servo license](https://github.com/servo/servo/blob/v0.9.0/LICENSE) · [Upstream packaging script](https://github.com/servo/servo/blob/v0.9.0/python/servo/package_commands.py)
