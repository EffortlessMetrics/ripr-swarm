//! Which modules and other blocks enclose each line of a Rust source.

/// The module-nesting stack in force at the start of every line of a source
/// (#13577). A pure function of the source text, so a run builds it once per
/// distinct text and every probe's [`shares_module_scope`] question reads it:
/// a diff that touches a large file used to re-mask and re-scan that whole
/// file once per candidate helper per probe.
#[derive(Clone)]
pub(in crate::analysis) struct ModuleScopes(std::rc::Rc<Table>);

/// Every block of the source once, each naming the block around it. A stack
/// kept per line held one entry per open brace per line, which ran a file of
/// deeply nested blocks out of memory.
struct Table {
    /// Block 0 is the file itself.
    blocks: Vec<Block>,
    /// The innermost block open at the start of each line, first line first.
    by_line: Vec<usize>,
}

struct Block {
    around: usize,
    depth: usize,
    /// The `mod` name, when the block is a module's.
    module: Option<String>,
}

#[cfg(test)]
thread_local! {
    /// Test witness: module-scope tables built (not served from the run memo)
    /// on this thread.
    pub(in crate::analysis) static MODULE_SCOPE_BUILDS: std::cell::Cell<usize> =
        const { std::cell::Cell::new(0) };
}

/// The scopes of `source`, built once per run scope (see
/// [`crate::analysis::syntax::run_memo`]) and rebuilt on every call outside
/// one.
pub(in crate::analysis) fn module_scopes(source: &str) -> ModuleScopes {
    crate::analysis::syntax::run_memo::memoize(
        crate::analysis::syntax::run_memo::Product::ModuleScopes,
        0,
        source,
        || build_module_scopes(source),
    )
}

fn build_module_scopes(source: &str) -> ModuleScopes {
    #[cfg(test)]
    MODULE_SCOPE_BUILDS.with(|builds| builds.set(builds.get() + 1));
    let masked = crate::analysis::extract::mask_comments_and_strings(source);
    let mut blocks = vec![Block {
        around: 0,
        depth: 0,
        module: None,
    }];
    let mut by_line = Vec::new();
    let mut current = 0usize;
    for line in masked.lines() {
        by_line.push(current);
        let mut words = line.split_whitespace().peekable();
        let mut module: Option<String> = None;
        while let Some(word) = words.next() {
            if word == "mod"
                && let Some(name) = words.peek()
            {
                module = Some(name.trim_end_matches('{').to_string());
            }
        }
        for ch in line.chars() {
            match ch {
                '{' => {
                    blocks.push(Block {
                        around: current,
                        depth: blocks[current].depth + 1,
                        module: module.take(),
                    });
                    current = blocks.len() - 1;
                }
                // The file is its own surrounding block, so a stray closing
                // brace stays there.
                '}' => current = blocks[current].around,
                _ => {}
            }
        }
    }
    ModuleScopes(std::rc::Rc::new(Table { blocks, by_line }))
}

impl ModuleScopes {
    fn block_at(&self, line: usize) -> Option<usize> {
        self.0.by_line.get(line.checked_sub(1)?).copied()
    }

    /// The blocks around a line, innermost first: the module name, or `None`
    /// for a block that is not a module's.
    fn enclosing(&self, block: usize) -> impl Iterator<Item = Option<&str>> {
        let mut at = block;
        std::iter::from_fn(move || {
            let block = &self.0.blocks[at];
            (block.depth > 0).then(|| {
                at = block.around;
                block.module.as_deref()
            })
        })
    }

    /// Whether two blocks sit in equal chains of blocks.
    fn same_chain(&self, left: usize, right: usize) -> bool {
        left == right
            || (self.0.blocks[left].depth == self.0.blocks[right].depth
                && self.enclosing(left).eq(self.enclosing(right)))
    }

    /// The named modules that enclose a line, outermost first. `None` when
    /// the line is unknown or sits inside any brace that is not a module's.
    pub(in crate::analysis) fn modules_at(&self, line: usize) -> Option<Vec<&str>> {
        let mut modules = self
            .enclosing(self.block_at(line)?)
            .collect::<Option<Vec<_>>>()?;
        modules.reverse();
        Some(modules)
    }

    /// [`shares_module_scope`] over the stored scopes.
    pub(in crate::analysis) fn shares(
        &self,
        declaration_line: usize,
        function_lines: &[usize],
    ) -> bool {
        let Some(declared) = self.block_at(declaration_line) else {
            return false;
        };
        if self.enclosing(declared).any(|name| name.is_none()) {
            return false;
        }
        function_lines.iter().all(|line| {
            self.block_at(*line)
                .is_some_and(|function| self.same_chain(function, declared))
        })
    }

    /// The chain of inline `mod` names in force at `line`, outermost first,
    /// ignoring non-module blocks. `None` when the line is outside the
    /// scanned source (#14508 review).
    pub(in crate::analysis) fn module_chain_at(&self, line: usize) -> Option<Vec<&str>> {
        let mut chain = self
            .enclosing(self.block_at(line)?)
            .flatten()
            .collect::<Vec<_>>();
        chain.reverse();
        Some(chain)
    }

    /// Whether the chain of `mod` items in force at `declaration_line` is at
    /// least as deep as `use_module_depth` and is a prefix of the chain at
    /// `call_line`. That is a declaration in the import's module or a nested
    /// module, and in the call's module or an enclosing one. A declaration in
    /// an enclosing module than the import is shadowed by the import, so it
    /// does not withhold the call (#14508 review).
    pub(in crate::analysis) fn declaration_shadows_import(
        &self,
        declaration_line: usize,
        use_module_depth: usize,
        call_line: usize,
    ) -> bool {
        // A non-module block (`impl`, `fn`, or a bare block) around the
        // declaration is not a module scope. Dropping that marker would make
        // an associated or block-local function look like a root declaration
        // and falsely shadow a genuine import (#14508 review).
        let (Some(declared), Some(used)) = (
            self.modules_at(declaration_line),
            self.module_chain_at(call_line),
        ) else {
            return false;
        };
        declared.len() >= use_module_depth
            && declared.len() <= used.len()
            && declared
                .iter()
                .zip(used.iter())
                .all(|(declared, used)| declared == used)
    }
}

#[cfg(test)]
mod tests;
