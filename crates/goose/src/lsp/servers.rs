use crate::lsp::{ServerDef, ServerInfo};
use std::path::{Path, PathBuf};
use tokio::process::Command;

// ---------------------------------------------------------------------------
// Helper functions
// ---------------------------------------------------------------------------

/// Walk up from `file` looking for any file matching `targets`.
/// Stop at `boundary` (inclusive). Returns the directory containing the match.
pub fn nearest_root(file: &Path, targets: &[&str], boundary: &Path) -> Option<PathBuf> {
    let mut dir = file.parent()?;
    loop {
        for target in targets {
            if dir.join(target).exists() {
                return Some(dir.to_path_buf());
            }
        }
        if dir == boundary {
            return None;
        }
        dir = dir.parent()?;
    }
}

/// Like `nearest_root` but returns `boundary` as fallback.
pub fn nearest_root_or_boundary(file: &Path, targets: &[&str], boundary: &Path) -> Option<PathBuf> {
    nearest_root(file, targets, boundary).or_else(|| Some(boundary.to_path_buf()))
}

/// Walk up looking for exclude patterns; if found, return None.
pub fn nearest_root_excluding(
    file: &Path,
    include: &[&str],
    exclude: &[&str],
    boundary: &Path,
) -> Option<PathBuf> {
    if nearest_root(file, exclude, boundary).is_some() {
        return None;
    }
    nearest_root_or_boundary(file, include, boundary)
}

pub fn find_binary(name: &str) -> Option<PathBuf> {
    which::which(name).ok()
}

fn spawn_stdio(bin: &Path, args: &[&str], cwd: &Path) -> Option<tokio::process::Child> {
    Command::new(bin)
        .args(args)
        .current_dir(cwd)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn()
        .ok()
}

// ---------------------------------------------------------------------------
// Lock-file / common targets
// ---------------------------------------------------------------------------

const LOCK_FILES: &[&str] = &[
    "package-lock.json",
    "yarn.lock",
    "pnpm-lock.yaml",
    "package.json",
];

const DENO_FILES: &[&str] = &["deno.json", "deno.jsonc"];

// ---------------------------------------------------------------------------
// Main entry point
// ---------------------------------------------------------------------------

pub fn builtin_servers(project_root: PathBuf) -> Vec<ServerDef> {
    let mut servers: Vec<ServerDef> = Vec::new();

    // 1. deno
    {
        let root = project_root.clone();
        servers.push(ServerDef {
            info: ServerInfo {
                id: "deno".to_string(),
                extensions: vec![
                    ".ts".to_string(),
                    ".tsx".to_string(),
                    ".js".to_string(),
                    ".jsx".to_string(),
                    ".mjs".to_string(),
                ],
            },
            root_finder: Box::new(move |file| nearest_root(file, DENO_FILES, &root)),
            spawn: Box::new(|cwd| {
                let bin = find_binary("deno")?;
                spawn_stdio(&bin, &["lsp"], cwd)
            }),
            initialization_options: None,
        });
    }

    // 2. typescript
    {
        let root = project_root.clone();
        servers.push(ServerDef {
            info: ServerInfo {
                id: "typescript".to_string(),
                extensions: vec![
                    ".ts".to_string(),
                    ".tsx".to_string(),
                    ".js".to_string(),
                    ".jsx".to_string(),
                    ".mjs".to_string(),
                    ".cjs".to_string(),
                    ".mts".to_string(),
                    ".cts".to_string(),
                ],
            },
            root_finder: Box::new(move |file| {
                nearest_root_excluding(file, LOCK_FILES, DENO_FILES, &root)
            }),
            spawn: Box::new(|cwd| {
                let bin = find_binary("typescript-language-server")?;
                spawn_stdio(&bin, &["--stdio"], cwd)
            }),
            initialization_options: None,
        });
    }

    // 3. vue
    {
        let root = project_root.clone();
        servers.push(ServerDef {
            info: ServerInfo {
                id: "vue".to_string(),
                extensions: vec![".vue".to_string()],
            },
            root_finder: Box::new(move |file| {
                nearest_root_or_boundary(file, LOCK_FILES, &root)
            }),
            spawn: Box::new(|cwd| {
                let bin = find_binary("vue-language-server")?;
                spawn_stdio(&bin, &["--stdio"], cwd)
            }),
            initialization_options: Some(serde_json::json!({})),
        });
    }

    // 4. eslint
    {
        let root = project_root.clone();
        servers.push(ServerDef {
            info: ServerInfo {
                id: "eslint".to_string(),
                extensions: vec![
                    ".ts".to_string(),
                    ".tsx".to_string(),
                    ".js".to_string(),
                    ".jsx".to_string(),
                    ".mjs".to_string(),
                    ".cjs".to_string(),
                    ".mts".to_string(),
                    ".cts".to_string(),
                    ".vue".to_string(),
                ],
            },
            root_finder: Box::new(move |file| {
                nearest_root_or_boundary(file, LOCK_FILES, &root)
            }),
            spawn: Box::new(|cwd| {
                let bin = find_binary("vscode-eslint-language-server")?;
                spawn_stdio(&bin, &["--stdio"], cwd)
            }),
            initialization_options: None,
        });
    }

    // 5. biome
    {
        let root = project_root.clone();
        let biome_targets: &[&str] = &[
            "biome.json",
            "biome.jsonc",
            "package-lock.json",
            "yarn.lock",
            "pnpm-lock.yaml",
            "package.json",
        ];
        let biome_targets_owned: Vec<String> = biome_targets.iter().map(|s| s.to_string()).collect();
        servers.push(ServerDef {
            info: ServerInfo {
                id: "biome".to_string(),
                extensions: vec![
                    ".ts".to_string(),
                    ".tsx".to_string(),
                    ".js".to_string(),
                    ".jsx".to_string(),
                    ".mjs".to_string(),
                    ".cjs".to_string(),
                    ".mts".to_string(),
                    ".cts".to_string(),
                    ".json".to_string(),
                    ".jsonc".to_string(),
                    ".vue".to_string(),
                    ".astro".to_string(),
                    ".svelte".to_string(),
                    ".css".to_string(),
                    ".graphql".to_string(),
                    ".gql".to_string(),
                    ".html".to_string(),
                ],
            },
            root_finder: Box::new(move |file| {
                let targets: Vec<&str> = biome_targets_owned.iter().map(|s| s.as_str()).collect();
                nearest_root_or_boundary(file, &targets, &root)
            }),
            spawn: Box::new(|cwd| {
                let bin = find_binary("biome")?;
                spawn_stdio(&bin, &["lsp-proxy", "--stdio"], cwd)
            }),
            initialization_options: None,
        });
    }

    // 6. oxlint
    {
        let root = project_root.clone();
        let oxlint_targets: &[&str] = &[
            ".oxlintrc.json",
            "package-lock.json",
            "yarn.lock",
            "pnpm-lock.yaml",
            "package.json",
        ];
        let oxlint_targets_owned: Vec<String> = oxlint_targets.iter().map(|s| s.to_string()).collect();
        servers.push(ServerDef {
            info: ServerInfo {
                id: "oxlint".to_string(),
                extensions: vec![
                    ".ts".to_string(),
                    ".tsx".to_string(),
                    ".js".to_string(),
                    ".jsx".to_string(),
                    ".mjs".to_string(),
                    ".cjs".to_string(),
                    ".mts".to_string(),
                    ".cts".to_string(),
                    ".vue".to_string(),
                    ".astro".to_string(),
                    ".svelte".to_string(),
                ],
            },
            root_finder: Box::new(move |file| {
                let targets: Vec<&str> = oxlint_targets_owned.iter().map(|s| s.as_str()).collect();
                nearest_root_or_boundary(file, &targets, &root)
            }),
            spawn: Box::new(|cwd| {
                if let Some(bin) = find_binary("oxc_language_server") {
                    return spawn_stdio(&bin, &[], cwd);
                }
                let bin = find_binary("oxlint")?;
                spawn_stdio(&bin, &["--lsp"], cwd)
            }),
            initialization_options: None,
        });
    }

    // 7. svelte
    {
        let root = project_root.clone();
        servers.push(ServerDef {
            info: ServerInfo {
                id: "svelte".to_string(),
                extensions: vec![".svelte".to_string()],
            },
            root_finder: Box::new(move |file| {
                nearest_root_or_boundary(file, LOCK_FILES, &root)
            }),
            spawn: Box::new(|cwd| {
                let bin = find_binary("svelteserver")?;
                spawn_stdio(&bin, &["--stdio"], cwd)
            }),
            initialization_options: Some(serde_json::json!({})),
        });
    }

    // 8. astro
    {
        let root = project_root.clone();
        servers.push(ServerDef {
            info: ServerInfo {
                id: "astro".to_string(),
                extensions: vec![".astro".to_string()],
            },
            root_finder: Box::new(move |file| {
                nearest_root_or_boundary(file, LOCK_FILES, &root)
            }),
            spawn: Box::new(|cwd| {
                let bin = find_binary("astro-ls")?;
                spawn_stdio(&bin, &["--stdio"], cwd)
            }),
            initialization_options: None,
        });
    }

    // 9. prisma
    {
        let root = project_root.clone();
        servers.push(ServerDef {
            info: ServerInfo {
                id: "prisma".to_string(),
                extensions: vec![".prisma".to_string()],
            },
            root_finder: Box::new(move |file| {
                nearest_root(file, &["schema.prisma"], &root)
            }),
            spawn: Box::new(|cwd| {
                let bin = find_binary("prisma")?;
                spawn_stdio(&bin, &["language-server"], cwd)
            }),
            initialization_options: None,
        });
    }

    // 10. pyright
    {
        let root = project_root.clone();
        let py_targets: &[&str] = &[
            "pyproject.toml",
            "setup.py",
            "setup.cfg",
            "requirements.txt",
            "Pipfile",
            "pyrightconfig.json",
        ];
        let py_targets_owned: Vec<String> = py_targets.iter().map(|s| s.to_string()).collect();
        servers.push(ServerDef {
            info: ServerInfo {
                id: "pyright".to_string(),
                extensions: vec![".py".to_string(), ".pyi".to_string()],
            },
            root_finder: Box::new(move |file| {
                let targets: Vec<&str> = py_targets_owned.iter().map(|s| s.as_str()).collect();
                nearest_root_or_boundary(file, &targets, &root)
            }),
            spawn: Box::new(|cwd| {
                let bin = find_binary("pyright-langserver")?;
                spawn_stdio(&bin, &["--stdio"], cwd)
            }),
            initialization_options: None,
        });
    }

    // 11. gopls
    {
        let root = project_root.clone();
        servers.push(ServerDef {
            info: ServerInfo {
                id: "gopls".to_string(),
                extensions: vec![".go".to_string()],
            },
            root_finder: Box::new(move |file| {
                nearest_root(file, &["go.work"], &root)
                    .or_else(|| nearest_root(file, &["go.mod", "go.sum"], &root))
            }),
            spawn: Box::new(|cwd| {
                let bin = find_binary("gopls")?;
                spawn_stdio(&bin, &[], cwd)
            }),
            initialization_options: None,
        });
    }

    // 12. rust-analyzer
    {
        let root = project_root.clone();
        servers.push(ServerDef {
            info: ServerInfo {
                id: "rust".to_string(),
                extensions: vec![".rs".to_string()],
            },
            root_finder: Box::new(move |file| {
                nearest_root(file, &["Cargo.toml", "Cargo.lock"], &root)
            }),
            spawn: Box::new(|cwd| {
                let bin = find_binary("rust-analyzer")?;
                spawn_stdio(&bin, &[], cwd)
            }),
            initialization_options: None,
        });
    }

    // 13. clangd
    {
        let root = project_root.clone();
        let clang_targets: &[&str] = &[
            "compile_commands.json",
            "compile_flags.txt",
            ".clangd",
            "CMakeLists.txt",
            "Makefile",
        ];
        let clang_targets_owned: Vec<String> = clang_targets.iter().map(|s| s.to_string()).collect();
        servers.push(ServerDef {
            info: ServerInfo {
                id: "clangd".to_string(),
                extensions: vec![
                    ".c".to_string(),
                    ".cpp".to_string(),
                    ".cc".to_string(),
                    ".cxx".to_string(),
                    ".c++".to_string(),
                    ".h".to_string(),
                    ".hpp".to_string(),
                    ".hh".to_string(),
                    ".hxx".to_string(),
                    ".h++".to_string(),
                ],
            },
            root_finder: Box::new(move |file| {
                let targets: Vec<&str> = clang_targets_owned.iter().map(|s| s.as_str()).collect();
                nearest_root_or_boundary(file, &targets, &root)
            }),
            spawn: Box::new(|cwd| {
                let bin = find_binary("clangd")?;
                spawn_stdio(&bin, &["--background-index", "--clang-tidy"], cwd)
            }),
            initialization_options: None,
        });
    }

    // 14. jdtls
    {
        let root = project_root.clone();
        let java_targets: &[&str] = &[
            "pom.xml",
            "build.gradle",
            "build.gradle.kts",
            ".project",
            ".classpath",
        ];
        let java_targets_owned: Vec<String> = java_targets.iter().map(|s| s.to_string()).collect();
        servers.push(ServerDef {
            info: ServerInfo {
                id: "jdtls".to_string(),
                extensions: vec![".java".to_string()],
            },
            root_finder: Box::new(move |file| {
                let targets: Vec<&str> = java_targets_owned.iter().map(|s| s.as_str()).collect();
                nearest_root(file, &targets, &root)
            }),
            spawn: Box::new(|cwd| {
                let bin = find_binary("jdtls")?;
                spawn_stdio(&bin, &[], cwd)
            }),
            initialization_options: None,
        });
    }

    // 15. kotlin-ls
    {
        let root = project_root.clone();
        let kotlin_targets: &[&str] = &[
            "settings.gradle.kts",
            "settings.gradle",
            "build.gradle.kts",
            "build.gradle",
            "pom.xml",
        ];
        let kotlin_targets_owned: Vec<String> = kotlin_targets.iter().map(|s| s.to_string()).collect();
        servers.push(ServerDef {
            info: ServerInfo {
                id: "kotlin-ls".to_string(),
                extensions: vec![".kt".to_string(), ".kts".to_string()],
            },
            root_finder: Box::new(move |file| {
                let targets: Vec<&str> = kotlin_targets_owned.iter().map(|s| s.as_str()).collect();
                nearest_root(file, &targets, &root)
            }),
            spawn: Box::new(|cwd| {
                let bin = find_binary("kotlin-language-server")?;
                spawn_stdio(&bin, &[], cwd)
            }),
            initialization_options: None,
        });
    }

    // 16. ruby-lsp
    {
        let root = project_root.clone();
        servers.push(ServerDef {
            info: ServerInfo {
                id: "ruby-lsp".to_string(),
                extensions: vec![
                    ".rb".to_string(),
                    ".rake".to_string(),
                    ".gemspec".to_string(),
                    ".ru".to_string(),
                ],
            },
            root_finder: Box::new(move |file| nearest_root(file, &["Gemfile"], &root)),
            spawn: Box::new(|cwd| {
                let bin = find_binary("rubocop")?;
                spawn_stdio(&bin, &["--lsp"], cwd)
            }),
            initialization_options: None,
        });
    }

    // 17. csharp
    {
        let root = project_root.clone();
        let cs_targets: &[&str] = &[".slnx", ".sln", ".csproj", "global.json"];
        let cs_targets_owned: Vec<String> = cs_targets.iter().map(|s| s.to_string()).collect();
        servers.push(ServerDef {
            info: ServerInfo {
                id: "csharp".to_string(),
                extensions: vec![".cs".to_string()],
            },
            root_finder: Box::new(move |file| {
                let targets: Vec<&str> = cs_targets_owned.iter().map(|s| s.as_str()).collect();
                nearest_root(file, &targets, &root)
            }),
            spawn: Box::new(|cwd| {
                let bin = find_binary("csharp-ls")?;
                spawn_stdio(&bin, &[], cwd)
            }),
            initialization_options: None,
        });
    }

    // 18. fsharp
    {
        let root = project_root.clone();
        let fs_targets: &[&str] = &[".slnx", ".sln", ".fsproj", "global.json"];
        let fs_targets_owned: Vec<String> = fs_targets.iter().map(|s| s.to_string()).collect();
        servers.push(ServerDef {
            info: ServerInfo {
                id: "fsharp".to_string(),
                extensions: vec![
                    ".fs".to_string(),
                    ".fsi".to_string(),
                    ".fsx".to_string(),
                    ".fsscript".to_string(),
                ],
            },
            root_finder: Box::new(move |file| {
                let targets: Vec<&str> = fs_targets_owned.iter().map(|s| s.as_str()).collect();
                nearest_root(file, &targets, &root)
            }),
            spawn: Box::new(|cwd| {
                let bin = find_binary("fsautocomplete")?;
                spawn_stdio(&bin, &[], cwd)
            }),
            initialization_options: None,
        });
    }

    // 19. sourcekit-lsp
    {
        let root = project_root.clone();
        servers.push(ServerDef {
            info: ServerInfo {
                id: "sourcekit-lsp".to_string(),
                extensions: vec![".swift".to_string()],
            },
            root_finder: Box::new(move |file| nearest_root(file, &["Package.swift"], &root)),
            spawn: Box::new(|cwd| {
                let bin = find_binary("sourcekit-lsp")?;
                spawn_stdio(&bin, &[], cwd)
            }),
            initialization_options: None,
        });
    }

    // 20. elixir-ls
    {
        let root = project_root.clone();
        servers.push(ServerDef {
            info: ServerInfo {
                id: "elixir-ls".to_string(),
                extensions: vec![".ex".to_string(), ".exs".to_string()],
            },
            root_finder: Box::new(move |file| {
                nearest_root(file, &["mix.exs", "mix.lock"], &root)
            }),
            spawn: Box::new(|cwd| {
                let bin = find_binary("elixir-ls")?;
                spawn_stdio(&bin, &[], cwd)
            }),
            initialization_options: None,
        });
    }

    // 21. zls
    {
        let root = project_root.clone();
        servers.push(ServerDef {
            info: ServerInfo {
                id: "zls".to_string(),
                extensions: vec![".zig".to_string(), ".zon".to_string()],
            },
            root_finder: Box::new(move |file| nearest_root(file, &["build.zig"], &root)),
            spawn: Box::new(|cwd| {
                let bin = find_binary("zls")?;
                spawn_stdio(&bin, &[], cwd)
            }),
            initialization_options: None,
        });
    }

    // 22. yaml-ls
    {
        let root = project_root.clone();
        servers.push(ServerDef {
            info: ServerInfo {
                id: "yaml-ls".to_string(),
                extensions: vec![".yaml".to_string(), ".yml".to_string()],
            },
            root_finder: Box::new(move |_file| Some(root.clone())),
            spawn: Box::new(|cwd| {
                let bin = find_binary("yaml-language-server")?;
                spawn_stdio(&bin, &["--stdio"], cwd)
            }),
            initialization_options: None,
        });
    }

    // 23. lua-ls
    {
        let root = project_root.clone();
        let lua_targets: &[&str] = &[
            ".luarc.json",
            ".luarc.jsonc",
            ".luacheckrc",
            ".stylua.toml",
            "stylua.toml",
            "selene.toml",
            "selene.yml",
        ];
        let lua_targets_owned: Vec<String> = lua_targets.iter().map(|s| s.to_string()).collect();
        servers.push(ServerDef {
            info: ServerInfo {
                id: "lua-ls".to_string(),
                extensions: vec![".lua".to_string()],
            },
            root_finder: Box::new(move |file| {
                let targets: Vec<&str> = lua_targets_owned.iter().map(|s| s.as_str()).collect();
                nearest_root_or_boundary(file, &targets, &root)
            }),
            spawn: Box::new(|cwd| {
                let bin = find_binary("lua-language-server")?;
                spawn_stdio(&bin, &[], cwd)
            }),
            initialization_options: None,
        });
    }

    // 24. php-intelephense
    {
        let root = project_root.clone();
        let php_targets: &[&str] = &["composer.json", "composer.lock", ".php-version"];
        let php_targets_owned: Vec<String> = php_targets.iter().map(|s| s.to_string()).collect();
        servers.push(ServerDef {
            info: ServerInfo {
                id: "php-intelephense".to_string(),
                extensions: vec![".php".to_string()],
            },
            root_finder: Box::new(move |file| {
                let targets: Vec<&str> = php_targets_owned.iter().map(|s| s.as_str()).collect();
                nearest_root_or_boundary(file, &targets, &root)
            }),
            spawn: Box::new(|cwd| {
                let bin = find_binary("intelephense")?;
                spawn_stdio(&bin, &["--stdio"], cwd)
            }),
            initialization_options: Some(serde_json::json!({"telemetry": {"enabled": false}})),
        });
    }

    // 25. dart
    {
        let root = project_root.clone();
        servers.push(ServerDef {
            info: ServerInfo {
                id: "dart".to_string(),
                extensions: vec![".dart".to_string()],
            },
            root_finder: Box::new(move |file| {
                nearest_root(file, &["pubspec.yaml", "analysis_options.yaml"], &root)
            }),
            spawn: Box::new(|cwd| {
                let bin = find_binary("dart")?;
                spawn_stdio(&bin, &["language-server", "--lsp"], cwd)
            }),
            initialization_options: None,
        });
    }

    // 26. ocaml
    {
        let root = project_root.clone();
        servers.push(ServerDef {
            info: ServerInfo {
                id: "ocaml".to_string(),
                extensions: vec![".ml".to_string(), ".mli".to_string()],
            },
            root_finder: Box::new(move |file| {
                nearest_root(file, &["dune-project", "dune", ".ocamlformat"], &root)
            }),
            spawn: Box::new(|cwd| {
                let bin = find_binary("ocamllsp")?;
                spawn_stdio(&bin, &[], cwd)
            }),
            initialization_options: None,
        });
    }

    // 27. bash-ls
    {
        let root = project_root.clone();
        servers.push(ServerDef {
            info: ServerInfo {
                id: "bash-ls".to_string(),
                extensions: vec![".sh".to_string(), ".bash".to_string()],
            },
            root_finder: Box::new(move |_file| Some(root.clone())),
            spawn: Box::new(|cwd| {
                let bin = find_binary("bash-language-server")?;
                spawn_stdio(&bin, &["start"], cwd)
            }),
            initialization_options: None,
        });
    }

    // 28. terraform-ls
    {
        let root = project_root.clone();
        let tf_targets: &[&str] = &["main.tf", ".terraform", "terraform.tfstate"];
        let tf_targets_owned: Vec<String> = tf_targets.iter().map(|s| s.to_string()).collect();
        servers.push(ServerDef {
            info: ServerInfo {
                id: "terraform-ls".to_string(),
                extensions: vec![".tf".to_string(), ".tfvars".to_string()],
            },
            root_finder: Box::new(move |file| {
                let targets: Vec<&str> = tf_targets_owned.iter().map(|s| s.as_str()).collect();
                nearest_root(file, &targets, &root)
            }),
            spawn: Box::new(|cwd| {
                let bin = find_binary("terraform-ls")?;
                spawn_stdio(&bin, &["serve"], cwd)
            }),
            initialization_options: None,
        });
    }

    // 29. texlab
    {
        let root = project_root.clone();
        let tex_targets: &[&str] = &["latexmkrc", ".latexmkrc", "texlabrc.toml"];
        let tex_targets_owned: Vec<String> = tex_targets.iter().map(|s| s.to_string()).collect();
        servers.push(ServerDef {
            info: ServerInfo {
                id: "texlab".to_string(),
                extensions: vec![
                    ".tex".to_string(),
                    ".bib".to_string(),
                    ".sty".to_string(),
                ],
            },
            root_finder: Box::new(move |file| {
                let targets: Vec<&str> = tex_targets_owned.iter().map(|s| s.as_str()).collect();
                nearest_root_or_boundary(file, &targets, &root)
            }),
            spawn: Box::new(|cwd| {
                let bin = find_binary("texlab")?;
                spawn_stdio(&bin, &[], cwd)
            }),
            initialization_options: None,
        });
    }

    // 30. dockerfile-ls
    {
        let root = project_root.clone();
        servers.push(ServerDef {
            info: ServerInfo {
                id: "dockerfile-ls".to_string(),
                extensions: vec![".dockerfile".to_string()],
            },
            root_finder: Box::new(move |file| {
                let filename = file
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("");
                if filename.starts_with("Dockerfile") {
                    Some(root.clone())
                } else {
                    None
                }
            }),
            spawn: Box::new(|cwd| {
                let bin = find_binary("docker-langserver")?;
                spawn_stdio(&bin, &["--stdio"], cwd)
            }),
            initialization_options: None,
        });
    }

    // 31. gleam
    {
        let root = project_root.clone();
        servers.push(ServerDef {
            info: ServerInfo {
                id: "gleam".to_string(),
                extensions: vec![".gleam".to_string()],
            },
            root_finder: Box::new(move |file| nearest_root(file, &["gleam.toml"], &root)),
            spawn: Box::new(|cwd| {
                let bin = find_binary("gleam")?;
                spawn_stdio(&bin, &["lsp"], cwd)
            }),
            initialization_options: None,
        });
    }

    // 32. clojure
    {
        let root = project_root.clone();
        let clj_targets: &[&str] = &["deps.edn", "project.clj", "shadow-cljs.edn"];
        let clj_targets_owned: Vec<String> = clj_targets.iter().map(|s| s.to_string()).collect();
        servers.push(ServerDef {
            info: ServerInfo {
                id: "clojure".to_string(),
                extensions: vec![
                    ".clj".to_string(),
                    ".cljs".to_string(),
                    ".cljc".to_string(),
                    ".edn".to_string(),
                ],
            },
            root_finder: Box::new(move |file| {
                let targets: Vec<&str> = clj_targets_owned.iter().map(|s| s.as_str()).collect();
                nearest_root(file, &targets, &root)
            }),
            spawn: Box::new(|cwd| {
                let bin = find_binary("clojure-lsp")?;
                spawn_stdio(&bin, &[], cwd)
            }),
            initialization_options: None,
        });
    }

    // 33. nixd
    {
        let root = project_root.clone();
        let nix_targets: &[&str] = &["flake.nix", "default.nix", "shell.nix"];
        let nix_targets_owned: Vec<String> = nix_targets.iter().map(|s| s.to_string()).collect();
        servers.push(ServerDef {
            info: ServerInfo {
                id: "nixd".to_string(),
                extensions: vec![".nix".to_string()],
            },
            root_finder: Box::new(move |file| {
                let targets: Vec<&str> = nix_targets_owned.iter().map(|s| s.as_str()).collect();
                nearest_root_or_boundary(file, &targets, &root)
            }),
            spawn: Box::new(|cwd| {
                let bin = find_binary("nixd")?;
                spawn_stdio(&bin, &[], cwd)
            }),
            initialization_options: None,
        });
    }

    // 34. tinymist
    {
        let root = project_root.clone();
        servers.push(ServerDef {
            info: ServerInfo {
                id: "tinymist".to_string(),
                extensions: vec![".typ".to_string()],
            },
            root_finder: Box::new(move |_file| Some(root.clone())),
            spawn: Box::new(|cwd| {
                let bin = find_binary("tinymist")?;
                spawn_stdio(&bin, &["lsp"], cwd)
            }),
            initialization_options: None,
        });
    }

    // 35. hls
    {
        let root = project_root.clone();
        let hls_targets: &[&str] = &["hie.yaml", "cabal.project", "stack.yaml"];
        let hls_targets_owned: Vec<String> = hls_targets.iter().map(|s| s.to_string()).collect();
        servers.push(ServerDef {
            info: ServerInfo {
                id: "hls".to_string(),
                extensions: vec![".hs".to_string(), ".lhs".to_string()],
            },
            root_finder: Box::new(move |file| {
                let targets: Vec<&str> = hls_targets_owned.iter().map(|s| s.as_str()).collect();
                nearest_root(file, &targets, &root)
            }),
            spawn: Box::new(|cwd| {
                let bin = find_binary("haskell-language-server-wrapper")?;
                spawn_stdio(&bin, &["--lsp"], cwd)
            }),
            initialization_options: None,
        });
    }

    servers
}
