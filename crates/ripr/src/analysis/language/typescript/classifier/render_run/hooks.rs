//! Component state of the bounded render run: hooks, effects and renders
//! until nothing changes any more.

use super::Machine;
use super::react::PageElement;
use super::value::*;
use std::collections::HashMap;
use std::rc::Rc;

/// One `render(...)` or `renderHook(...)`.
pub(super) struct Root<'a> {
    pub(super) element: Val<'a>,
    /// The `result` object of `renderHook`, for a hook root.
    pub(super) hook: Option<Rc<Object<'a>>>,
    pub(super) page: PageElement<'a>,
    pub(super) mounted: bool,
}

pub(super) struct Instance<'a> {
    component: Val<'a>,
    slots: Vec<Slot<'a>>,
    seen: bool,
}

enum Slot<'a> {
    State(Val<'a>),
    Memo(Val<'a>, Option<Vec<Val<'a>>>),
    Ref(Val<'a>),
    Effect {
        deps: Option<Vec<Val<'a>>>,
        cleanup: Option<Val<'a>>,
    },
}

struct PendingEffect<'a> {
    instance: Rc<str>,
    slot: usize,
    body: Val<'a>,
}

/// The component being rendered and its next hook slot.
pub(super) struct Rendering<'a> {
    instance: Rc<str>,
    next: usize,
    /// Layout effects, then passive effects.
    effects: [Vec<PendingEffect<'a>>; 2],
}

/// The hook state of every root.
#[derive(Default)]
pub(super) struct Tree<'a> {
    pub(super) roots: Vec<Root<'a>>,
    instances: HashMap<Rc<str>, Instance<'a>>,
    stack: Vec<Rendering<'a>>,
    pub(super) contexts: Vec<(Val<'a>, Val<'a>)>,
    ready: [Vec<PendingEffect<'a>>; 2],
    pub(super) changed: bool,
    /// Values typed into inputs React does not control.
    pub(super) typed: HashMap<Rc<str>, Val<'a>>,
    /// The value an input holds while its change event runs.
    pub(super) event_value: Option<(Rc<str>, Val<'a>)>,
}

/// Renders of one commit before React would report an update loop.
const MAX_RENDER_PASSES: usize = 20;

fn deps_equal<'a>(held: Option<&Vec<Val<'a>>>, next: Option<&Vec<Val<'a>>>) -> bool {
    matches!((held, next), (Some(a), Some(b))
        if a.len() == b.len() && a.iter().zip(b).all(|(a, b)| a.same(b)))
}

impl<'a> Machine<'a> {
    pub(super) fn mount(&mut self, element: Val<'a>, hook: Option<Rc<Object<'a>>>) -> Run<usize> {
        let index = self.tree.roots.len();
        self.tree.roots.push(Root {
            element,
            hook,
            page: PageElement {
                tag: "div",
                path: Rc::from(format!("r{index}")),
                props: Vec::new(),
                children: Vec::new(),
            },
            mounted: true,
        });
        self.tree.changed = true;
        self.settle()?;
        Ok(index)
    }

    /// Render again and run effects until nothing changes any more.
    pub(super) fn settle(&mut self) -> Run<()> {
        if self.in_act {
            return unknown("render inside act");
        }
        for _ in 0..MAX_RENDER_PASSES {
            if !self.tree.changed {
                return Ok(());
            }
            self.tree.changed = false;
            for instance in self.tree.instances.values_mut() {
                instance.seen = false;
            }
            for index in 0..self.tree.roots.len() {
                self.render_root(index)?;
            }
            let mut gone: Vec<Rc<str>> = self
                .tree
                .instances
                .iter()
                .filter(|(_, instance)| !instance.seen)
                .map(|(path, _)| Rc::clone(path))
                .collect();
            gone.sort();
            for path in gone {
                if let Some(instance) = self.tree.instances.remove(&path) {
                    self.clean_up(instance)?;
                }
            }
            self.handling = true;
            for phase in std::mem::take(&mut self.tree.ready) {
                self.run_effects(phase)?;
            }
            self.handling = false;
        }
        unknown("render loop")
    }

    fn clean_up(&mut self, instance: Instance<'a>) -> Run<()> {
        for slot in instance.slots {
            if let Slot::Effect {
                cleanup: Some(cleanup),
                ..
            } = slot
            {
                self.call(&cleanup, Vec::new())?;
            }
        }
        Ok(())
    }

    fn run_effects(&mut self, effects: Vec<PendingEffect<'a>>) -> Run<()> {
        let mut cleanups = Vec::new();
        for effect in &effects {
            if let Some(Slot::Effect { cleanup, .. }) = self
                .tree
                .instances
                .get_mut(&effect.instance)
                .and_then(|instance| instance.slots.get_mut(effect.slot))
            {
                cleanups.extend(cleanup.take());
            }
        }
        for cleanup in cleanups {
            self.call(&cleanup, Vec::new())?;
        }
        for effect in effects {
            let next = match self.call(&effect.body, Vec::new())? {
                Val::Undefined => None,
                Val::Fun(cleanup) => Some(Val::Fun(cleanup)),
                _ => return unknown("effect result"),
            };
            if let Some(Slot::Effect { cleanup, .. }) = self
                .tree
                .instances
                .get_mut(&effect.instance)
                .and_then(|instance| instance.slots.get_mut(effect.slot))
            {
                *cleanup = next;
            }
        }
        Ok(())
    }

    fn render_root(&mut self, index: usize) -> Run<()> {
        let Some(root) = self.tree.roots.get(index) else {
            return Ok(());
        };
        if !root.mounted {
            return Ok(());
        }
        let (element, hook) = (root.element.clone(), root.hook.clone());
        let path: Rc<str> = Rc::from(format!("r{index}"));
        self.rendering = true;
        self.scopes_before_render = self.scopes.len();
        let mut children = Vec::new();
        match hook {
            Some(result) => {
                let value = self.with_instance(&path, &element, |machine| {
                    machine.call(&element, Vec::new())
                })?;
                result.set("current", value);
            }
            None => self.render_value(&element, &path, &mut children)?,
        }
        self.rendering = false;
        if let Some(root) = self.tree.roots.get_mut(index) {
            root.page.children = children;
        }
        Ok(())
    }

    pub(super) fn unmount(&mut self, index: usize) -> Run<()> {
        if let Some(root) = self.tree.roots.get_mut(index) {
            root.mounted = false;
            root.page.children.clear();
        }
        self.tree.changed = true;
        self.settle()
    }

    pub(super) fn with_instance<T>(
        &mut self,
        path: &Rc<str>,
        component: &Val<'a>,
        run: impl FnOnce(&mut Self) -> Run<T>,
    ) -> Run<T> {
        let replaced = self
            .tree
            .instances
            .get(path)
            .is_some_and(|held| !held.component.same(component));
        if replaced
            && let Some(old) = self.tree.instances.remove(path)
            && old
                .slots
                .iter()
                .any(|slot| matches!(slot, Slot::Effect { .. }))
        {
            return unknown("component replaced in place");
        }
        let instance = self
            .tree
            .instances
            .entry(Rc::clone(path))
            .or_insert_with(|| Instance {
                component: component.clone(),
                slots: Vec::new(),
                seen: true,
            });
        instance.seen = true;
        self.tree.stack.push(Rendering {
            instance: Rc::clone(path),
            next: 0,
            effects: [Vec::new(), Vec::new()],
        });
        let result = run(self)?;
        if let Some(done) = self.tree.stack.pop() {
            for (ready, effects) in self.tree.ready.iter_mut().zip(done.effects) {
                ready.extend(effects);
            }
        }
        Ok(result)
    }

    /// The hook slot this call uses, created by `first` on the first render.
    fn slot(
        &mut self,
        first: impl FnOnce(&mut Self) -> Run<Slot<'a>>,
    ) -> Run<(Rc<str>, usize, bool)> {
        if !self.rendering {
            return unknown("hook outside a render");
        }
        let Some(rendering) = self.tree.stack.last_mut() else {
            return unknown("hook outside a component");
        };
        let (instance, index) = (Rc::clone(&rendering.instance), rendering.next);
        rendering.next += 1;
        let held = self
            .tree
            .instances
            .get(&instance)
            .is_some_and(|held| held.slots.len() > index);
        if !held {
            let slot = first(self)?;
            if let Some(held) = self.tree.instances.get_mut(&instance) {
                held.slots.push(slot);
            }
        }
        Ok((instance, index, !held))
    }

    fn slot_value(&self, instance: &Rc<str>, index: usize) -> Run<Val<'a>> {
        match self
            .tree
            .instances
            .get(instance)
            .and_then(|held| held.slots.get(index))
        {
            Some(Slot::State(value) | Slot::Memo(value, _) | Slot::Ref(value)) => Ok(value.clone()),
            _ => unknown("hook order"),
        }
    }

    pub(super) fn hook(&mut self, name: &str, arguments: Vec<Val<'a>>) -> Run<Val<'a>> {
        let mut arguments = arguments.into_iter();
        let first = arguments.next().unwrap_or(Val::Undefined);
        let second = arguments.next();
        let deps = |deps: &Option<Val<'a>>| match deps {
            None | Some(Val::Undefined) => Ok(None),
            Some(Val::Arr(values)) => Ok(Some(values.borrow().clone())),
            _ => unknown("dependency list"),
        };
        match name {
            "useState" => {
                let (instance, slot, _) = self.slot(|machine| {
                    Ok(Slot::State(match &first {
                        Val::Fun(_) => machine.call(&first, Vec::new())?,
                        _ => first,
                    }))
                })?;
                let value = self.slot_value(&instance, slot)?;
                let update = Val::Fun(Rc::new(Fun::Update {
                    instance,
                    slot,
                    reducer: None,
                }));
                Ok(list(vec![value, update]))
            }
            "useReducer" => {
                let start = second.unwrap_or(Val::Undefined);
                if arguments.next().is_some() {
                    return unknown("lazy reducer state");
                }
                let (instance, slot, _) = self.slot(|_| Ok(Slot::State(start)))?;
                let value = self.slot_value(&instance, slot)?;
                let update = Val::Fun(Rc::new(Fun::Update {
                    instance,
                    slot,
                    reducer: Some(first),
                }));
                Ok(list(vec![value, update]))
            }
            "useRef" => {
                let (instance, slot, _) =
                    self.slot(|_| Ok(Slot::Ref(object(vec![("current", first)], false))))?;
                self.slot_value(&instance, slot)
            }
            "useMemo" | "useCallback" => {
                let deps = deps(&second)?;
                let build = |machine: &mut Self| {
                    if name == "useMemo" {
                        machine.call(&first, Vec::new())
                    } else {
                        Ok(first.clone())
                    }
                };
                let (instance, slot, fresh) =
                    self.slot(|machine| Ok(Slot::Memo(build(machine)?, deps.clone())))?;
                let kept = match self
                    .tree
                    .instances
                    .get(&instance)
                    .and_then(|held| held.slots.get(slot))
                {
                    Some(Slot::Memo(_, held)) => fresh || deps_equal(held.as_ref(), deps.as_ref()),
                    _ => return unknown("hook order"),
                };
                if !kept {
                    let value = build(self)?;
                    if let Some(held) = self
                        .tree
                        .instances
                        .get_mut(&instance)
                        .and_then(|held| held.slots.get_mut(slot))
                    {
                        *held = Slot::Memo(value, deps);
                    }
                }
                self.slot_value(&instance, slot)
            }
            "useEffect" | "useLayoutEffect" => {
                let next = deps(&second)?;
                let (instance, slot, fresh) = self.slot(|_| {
                    Ok(Slot::Effect {
                        deps: next.clone(),
                        cleanup: None,
                    })
                })?;
                let Some(Slot::Effect { deps, .. }) = self
                    .tree
                    .instances
                    .get_mut(&instance)
                    .and_then(|held| held.slots.get_mut(slot))
                else {
                    return unknown("hook order");
                };
                if fresh || !deps_equal(deps.as_ref(), next.as_ref()) {
                    *deps = next;
                    let phase = usize::from(name == "useEffect");
                    if let Some(effects) = self
                        .tree
                        .stack
                        .last_mut()
                        .and_then(|rendering| rendering.effects.get_mut(phase))
                    {
                        effects.push(PendingEffect {
                            instance,
                            slot,
                            body: first,
                        });
                    }
                }
                Ok(Val::Undefined)
            }
            "useContext" => {
                let provided = self
                    .tree
                    .contexts
                    .iter()
                    .rev()
                    .find(|(context, _)| context.same(&first))
                    .map(|(_, value)| value.clone());
                match (provided, &first) {
                    (Some(value), _) => Ok(value),
                    (None, Val::Obj(context)) => match context.get("$default") {
                        Some(value) => Ok(value),
                        None => unknown("context"),
                    },
                    _ => unknown("context"),
                }
            }
            _ => unknown("hook"),
        }
    }

    pub(super) fn update_state(
        &mut self,
        instance: &Rc<str>,
        slot: usize,
        reducer: Option<&Val<'a>>,
        arguments: Vec<Val<'a>>,
    ) -> Run<Val<'a>> {
        if self.rendering {
            return unknown("state update while rendering");
        }
        if !self.handling && !self.in_act {
            return unknown("state update outside act");
        }
        // An unmounted component's update does nothing.
        if !self.tree.instances.contains_key(instance) {
            return Ok(Val::Undefined);
        }
        let held = self.slot_value(instance, slot)?;
        let argument = arguments.into_iter().next().unwrap_or(Val::Undefined);
        let next = match (reducer, &argument) {
            (Some(reducer), _) => self.call(reducer, vec![held.clone(), argument])?,
            (None, Val::Fun(_)) => self.call(&argument, vec![held.clone()])?,
            (None, _) => argument,
        };
        if !next.same(&held)
            && let Some(Slot::State(value)) = self
                .tree
                .instances
                .get_mut(instance)
                .and_then(|held| held.slots.get_mut(slot))
        {
            *value = next;
            self.tree.changed = true;
        }
        Ok(Val::Undefined)
    }
}
