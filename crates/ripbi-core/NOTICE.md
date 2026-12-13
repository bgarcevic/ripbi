# Third-party notices

## Best practice catalogs

The semantic model checks in `src/lint` implement the Microsoft Analysis Services best practice rules. The pinned Microsoft catalog is included at `src/lint/bpa/BPARules.json`. The Power BI report checks implement the executable rules from Fab Inspector's PBIR base catalog. Both catalogs are distributed under the MIT license. [Microsoft catalog](https://github.com/microsoft/Analysis-Services/blob/50e8ce5028dd7046e73974ec69cb79af225e41b0/BestPracticeRules/BPARules.json) · [Microsoft license](https://github.com/microsoft/Analysis-Services/blob/50e8ce5028dd7046e73974ec69cb79af225e41b0/LICENSE) · [Fab Inspector catalog](https://github.com/NatVanG/fab-inspector/blob/3bd9eee3bc06f6be9f5f1c0fec60bd2c446572db/Rules/Base-rules.json) · [Fab Inspector license](https://github.com/NatVanG/fab-inspector/blob/3bd9eee3bc06f6be9f5f1c0fec60bd2c446572db/LICENSE)

## Static analysis dependencies

The app readers use the following components under the MIT license.

- [tree-sitter](https://github.com/tree-sitter/tree-sitter/blob/da6fe9beb4f7f67beb75914ca8e0d48ae48d6406/LICENSE) — Copyright (c) 2018-2024 Max Brunsfeld
- tree-sitter-language — Copyright (c) 2018 Max Brunsfeld
- [tree-sitter-python](https://github.com/tree-sitter/tree-sitter-python/blob/bffb65a8cfe4e46290331dfef0dbf0ef3679de11/LICENSE) — Copyright (c) 2016 Max Brunsfeld
- [tree-sitter-typescript](https://github.com/tree-sitter/tree-sitter-typescript/blob/f975a621f4e7f532fe322e13c4f79495e0a7b2e7/LICENSE) — Copyright (c) 2017 Max Brunsfeld
- streaming-iterator — Copyright (c) 2016 Steven Fackler

## MIT License

The following terms apply to the dependencies above and to the catalogs.

Copyright (c) 2016 Microsoft

Copyright (c) 2024 Nat Van Gulck

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
