use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use proc_macro2::{Ident, TokenStream, TokenTree};
use syn::ext::IdentExt;
use syn::parse::discouraged::Speculative;
use syn::parse::{ParseStream, Parser};
use syn::punctuated::Punctuated;
use syn::visit::{self, Visit};
use syn::{Attribute, Meta, Token, UseTree};

// Keep the first source location per dependency so one new import doesn't flood CI.
pub type Graph = BTreeMap<String, BTreeMap<String, String>>;

pub fn scan(root: &Path) -> Graph {
    let mut graph = Graph::new();
    let mut scanner = Scanner {
        graph: &mut graph,
        owner: String::new(),
        depth: 0,
        inline: false,
        file: root.to_owned(),
        directory: root.parent().unwrap().to_owned(),
    };
    scanner.visit_source();
    graph
}

struct Scanner<'a> {
    graph: &'a mut Graph,
    owner: String,
    depth: usize,
    inline: bool,
    file: PathBuf,
    directory: PathBuf,
}

impl Scanner<'_> {
    fn visit_source(&mut self) {
        let source = fs::read_to_string(&self.file)
            .unwrap_or_else(|error| panic!("{}: {error}", self.file.display()));
        let file = syn::parse_file(&source).unwrap_or_else(|error| {
            panic!(
                "{}:{}: {error}",
                self.file.display(),
                error.span().start().line
            )
        });
        if !test_only(&file.attrs) {
            self.visit_file(&file);
        }
    }

    fn record<'a>(&mut self, mut segments: impl Iterator<Item = &'a Ident>) {
        // The library root can re-export a module's API without creating a caller.
        if self.depth == 0 {
            return;
        }

        let Some(first) = segments.find(|ident| *ident != "self") else {
            return;
        };

        // A relative path crosses this boundary only when it reaches the crate root.
        if first == "super" {
            for _ in 1..self.depth {
                if segments.next().is_none_or(|name| name != "super") {
                    return;
                }
            }
        } else if first != "crate" {
            return;
        }

        let location = format!("{}:{}", self.file.display(), first.span().start().line);
        let Some(target) = segments.next() else {
            panic!(
                "{location}: name the module explicitly instead of aliasing or glob-importing the crate root"
            );
        };
        let name = target.unraw().to_string();
        if name != self.owner {
            self.graph
                .entry(self.owner.clone())
                .or_default()
                .entry(name)
                .or_insert(location);
        }
    }

    fn imports<'a>(&mut self, tree: &'a UseTree, prefix: &mut Vec<&'a Ident>) {
        match tree {
            UseTree::Path(path) => {
                prefix.push(&path.ident);
                self.imports(&path.tree, prefix);
                prefix.pop();
            }
            UseTree::Group(group) => {
                for item in &group.items {
                    self.imports(item, prefix);
                }
            }
            UseTree::Glob(_) => self.record(prefix.iter().copied()),
            UseTree::Name(syn::UseName { ident, .. })
            | UseTree::Rename(syn::UseRename { ident, .. }) => {
                self.record(prefix.iter().copied().chain([ident]));
            }
        }
    }

    // Macro arguments are token trees, not ordinary expression nodes. Follow explicit
    // paths inside them without interpreting strings or expanding arbitrary macros.
    fn macro_paths(&mut self, tokens: TokenStream) {
        let scan = |input: ParseStream| {
            while !input.is_empty() {
                // Concrete items inside macro definitions can carry their own cfg.
                if input.peek(Token![#]) {
                    let fork = input.fork();
                    if let Ok(item) = fork.parse::<syn::Item>() {
                        self.visit_item(&item);
                        input.advance_to(&fork);
                        continue;
                    }
                }

                if input.peek(Ident::peek_any) && input.peek2(Token![!]) {
                    let fork = input.fork();
                    if let Ok(mac) = fork.parse::<syn::Macro>() {
                        self.visit_macro(&mac);
                        input.advance_to(&fork);
                        continue;
                    }
                }

                if input.peek(Token![use]) {
                    let fork = input.fork();
                    if let Ok(item) = fork.parse::<syn::ItemUse>() {
                        self.imports(&item.tree, &mut Vec::new());
                        input.advance_to(&fork);
                        continue;
                    }
                }

                if input.peek(Token![crate]) || input.peek(Token![super]) {
                    let mut segments = vec![input.call(Ident::parse_any)?];
                    while input.peek(Token![::]) && input.peek3(Ident::peek_any) {
                        input.parse::<Token![::]>()?;
                        segments.push(input.call(Ident::parse_any)?);
                    }
                    if segments.len() > 1 {
                        self.record(segments.iter());
                    }
                } else if let TokenTree::Group(group) = input.parse()? {
                    self.macro_paths(group.stream());
                }
            }
            Ok(())
        };
        scan.parse2(tokens).unwrap();
    }
}

// Syn stores attributes on each variant, including expressions and associated items.
// Skip the entire guarded subtree before collecting any paths from it.
macro_rules! visit_production {
    ($visit:ident, $kind:ident, $($variant:ident),+ $(,)?) => {
        fn $visit(&mut self, node: &'ast syn::$kind) {
            let guarded = match node {
                $(syn::$kind::$variant(item) => test_only(&item.attrs),)+
                _ => false,
            };
            if !guarded {
                visit::$visit(self, node);
            }
        }
    };
    ($visit:ident, $kind:ident) => {
        fn $visit(&mut self, node: &'ast syn::$kind) {
            if !test_only(&node.attrs) {
                visit::$visit(self, node);
            }
        }
    };
}

impl<'ast> Visit<'ast> for Scanner<'_> {
    visit_production!(
        visit_item,
        Item,
        Const,
        Enum,
        ExternCrate,
        Fn,
        ForeignMod,
        Impl,
        Macro,
        Mod,
        Static,
        Struct,
        Trait,
        TraitAlias,
        Type,
        Union,
        Use,
    );
    visit_production!(visit_impl_item, ImplItem, Const, Fn, Macro, Type);
    visit_production!(visit_trait_item, TraitItem, Const, Fn, Macro, Type);
    visit_production!(visit_foreign_item, ForeignItem, Fn, Static, Type, Macro);
    visit_production!(
        visit_expr, Expr, Array, Assign, Async, Await, Binary, Block, Break, Call, Cast, Closure,
        Const, Continue, Field, ForLoop, Group, If, Index, Infer, Let, Lit, Loop, Macro, Match,
        MethodCall, Paren, Path, Range, RawAddr, Reference, Repeat, Return, Struct, Try, TryBlock,
        Tuple, Unary, Unsafe, While, Yield,
    );
    visit_production!(visit_local, Local);
    visit_production!(visit_stmt_macro, StmtMacro);
    visit_production!(visit_arm, Arm);
    visit_production!(visit_variant, Variant);
    visit_production!(visit_field, Field);
    visit_production!(visit_field_value, FieldValue);
    visit_production!(visit_pat_type, PatType);
    visit_production!(visit_receiver, Receiver);

    fn visit_item_mod(&mut self, module: &'ast syn::ItemMod) {
        let name = module.ident.unraw().to_string();
        let owner = if self.depth == 0 {
            self.graph.entry(name.clone()).or_default();
            name.clone()
        } else {
            self.owner.clone()
        };

        let mut child = Scanner {
            graph: self.graph,
            owner,
            depth: self.depth + 1,
            inline: module.content.is_some(),
            directory: self.directory.join(&name),
            file: self.file.clone(),
        };

        for attr in &module.attrs {
            assert!(
                !conditional_path(&attr.meta),
                "{}:{}: use separate #[cfg] module declarations so every #[path] file is checked",
                self.file.display(),
                module.ident.span().start().line
            );
        }

        let explicit = module.attrs.iter().find_map(module_path);
        if module.content.is_some() {
            if let Some(path) = explicit {
                child.directory = self.directory.join(path);
            }
            visit::visit_item_mod(&mut child, module);
            return;
        }

        if let Some(path) = explicit {
            let base = if self.inline {
                &self.directory
            } else {
                self.file.parent().unwrap()
            };
            child.file = base.join(path);
            child.directory = child.file.parent().unwrap().to_owned();
        } else {
            child.file = self.directory.join(format!("{name}.rs"));
            if !child.file.is_file() {
                child.file = child.directory.join("mod.rs");
            }
        }
        child.visit_source();
    }

    // Visibility is a restriction on callers, not a dependency.
    fn visit_visibility(&mut self, _: &'ast syn::Visibility) {}

    fn visit_item_extern_crate(&mut self, item: &'ast syn::ItemExternCrate) {
        assert!(
            item.ident != "self",
            "{}: use crate:: paths instead of a crate alias",
            self.file.display()
        );
    }

    fn visit_item_use(&mut self, item: &'ast syn::ItemUse) {
        self.imports(&item.tree, &mut Vec::new());
    }

    fn visit_path(&mut self, path: &'ast syn::Path) {
        self.record(path.segments.iter().map(|segment| &segment.ident));
        visit::visit_path(self, path);
    }

    fn visit_macro(&mut self, mac: &'ast syn::Macro) {
        let path = &mac.path.segments;
        let standard = path.len() == 1
            || (path.len() == 2 && (path[0].ident == "std" || path[0].ident == "core"));
        let name = &path.last().unwrap().ident;
        if standard && name == "stringify" {
            return;
        }

        assert!(
            !(standard && name == "include"),
            "{}: use a declared module instead of include! so its dependencies are checked",
            self.file.display()
        );
        self.visit_path(&mac.path);
        self.macro_paths(mac.tokens.clone());
    }
}

fn conditional_path(meta: &Meta) -> bool {
    let Meta::List(list) = meta else {
        return false;
    };
    if !list.path.is_ident("cfg_attr") {
        return false;
    }

    list.parse_args_with(Punctuated::<Meta, Token![,]>::parse_terminated)
        .unwrap()
        .iter()
        .skip(1)
        .any(|attr| attr.path().is_ident("path") || conditional_path(attr))
}

fn module_path(attr: &Attribute) -> Option<String> {
    if !attr.path().is_ident("path") {
        return None;
    }

    let value = &attr.meta.require_name_value().unwrap().value;
    if let syn::Expr::Lit(syn::ExprLit {
        lit: syn::Lit::Str(path),
        ..
    }) = value
    {
        return Some(path.value());
    }
    panic!("Expected a literal file name in #[path]");
}

// Scan every platform. Skip only items that require a test build or the lint probes.
fn test_only(attrs: &[Attribute]) -> bool {
    attrs.iter().any(|attr| {
        attr.path().is_ident("test")
            || (attr.path().is_ident("cfg") && requires_test(&attr.parse_args().unwrap()))
    })
}

fn requires_test(meta: &Meta) -> bool {
    if meta.path().is_ident("test") || meta.path().is_ident("didakt_architecture") {
        return true;
    }

    let Meta::List(list) = meta else {
        return false;
    };
    let args = list
        .parse_args_with(Punctuated::<Meta, Token![,]>::parse_terminated)
        .unwrap();
    if list.path.is_ident("all") {
        return args.iter().any(requires_test);
    }
    list.path.is_ident("any") && !args.is_empty() && args.iter().all(requires_test)
}
