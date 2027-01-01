use super::list::{mount_child, reorder, unmount};
use super::*;
use std::{any::Any, collections::HashMap};

struct Member<K> {
    id: NodeId,
    input: Box<dyn Any>,
    nested: Option<Box<Children<K>>>,
}

struct Children<K> {
    parent: NodeId,
    current: HashMap<K, Member<K>>,
    next: HashMap<K, Member<K>>,
    order: Vec<NodeId>,
}
impl<K: Eq + Hash> Children<K> {
    fn new(parent: NodeId) -> Self {
        Self {
            parent,
            current: HashMap::new(),
            next: HashMap::new(),
            order: Vec::new(),
        }
    }

    fn write(&mut self, rt: &mut Runtime, tree: &TreeRef, emit: impl FnOnce(&mut Branch<K>)) {
        emit(&mut Branch {
            rt,
            tree,
            children: self,
        });
        if tree.borrow().nodes[self.parent].children != self.order {
            reorder(tree, self.parent, std::mem::take(&mut self.order));
        }
        self.order.clear();
        for (_, old) in self.current.drain() {
            unmount(rt, tree, old.id, true);
        }
        std::mem::swap(&mut self.current, &mut self.next);
    }
}

pub struct Branch<'a, K> {
    rt: &'a mut Runtime,
    tree: &'a TreeRef,
    children: &'a mut Children<K>,
}

impl Ui<'_> {
    pub fn compose<K: Eq + Hash + 'static, T: 'static>(
        &mut self,
        compute: impl Fn(&Rx) -> T + 'static,
        mut emit: impl FnMut(&mut Branch<K>, T) + 'static,
    ) {
        let v = self.add().modify(|n| n.fragment = true);
        let mut children = Children::new(v.id);
        let tree = v.tree;
        v.rt.structure_input(v.scope, bind(compute), move |rt, value: T| {
            children.write(rt, &tree, |out| emit(out, value));
        });
    }
}

impl<K: Eq + Hash> Branch<'_, K> {
    fn take<T: 'static>(&mut self, key: &K, group: bool) -> Option<Member<K>> {
        let children = &mut self.children;
        assert!(!children.next.contains_key(key), "duplicate sibling key");
        let old = children.current.get(key)?;
        (old.nested.is_some() == group && old.input.is::<T>())
            .then(|| children.current.remove(key).unwrap())
    }

    fn push(&mut self, key: K, member: Member<K>) {
        self.children.order.push(member.id);
        self.children.next.insert(key, member);
    }

    pub fn once(&mut self, key: K, build: impl FnOnce(&mut Ui)) {
        let member = self.take::<()>(&key, false).unwrap_or_else(|| {
            let (id, ()) = mount_child(self.rt, self.tree, self.children.parent, true, build);
            Member {
                id,
                input: Box::new(()),
                nested: None,
            }
        });
        self.push(key, member);
    }

    pub fn bind<T: PartialEq + 'static>(
        &mut self,
        key: K,
        value: T,
        build: impl FnOnce(&mut Ui, Read<T>),
    ) {
        self.bind_by(key, value, PartialEq::eq, build);
    }

    pub fn bind_by<T: 'static>(
        &mut self,
        key: K,
        value: T,
        same: impl FnOnce(&T, &T) -> bool,
        build: impl FnOnce(&mut Ui, Read<T>),
    ) {
        let member = self.member(&key, value, same, false, |ui, input| {
            build(ui, input);
            None
        });
        self.push(key, member);
    }

    pub fn group<T: PartialEq + 'static>(
        &mut self,
        key: K,
        value: T,
        build: impl for<'a> FnOnce(&'a mut Ui, Read<T>) -> View<'a>,
        children: impl FnOnce(&mut Branch<K>),
    ) {
        self.group_by(key, value, PartialEq::eq, build, children);
    }

    pub fn group_by<T: 'static>(
        &mut self,
        key: K,
        value: T,
        same: impl FnOnce(&T, &T) -> bool,
        build: impl for<'a> FnOnce(&'a mut Ui, Read<T>) -> View<'a>,
        children: impl FnOnce(&mut Branch<K>),
    ) {
        let mut member = self.member(&key, value, same, true, |ui, input| {
            let view = build(ui, input);
            let mut tree = view.tree.borrow_mut();
            let node = &tree.nodes[view.id];
            assert!(
                node.list.is_none()
                    && node.editor.is_none()
                    && node.text.is_none()
                    && node.image.is_none()
                    && (node.custom.is_none() || node.layout.placed.is_some()),
                "expected a container for keyed children"
            );
            let parent = tree.insert(Some(view.id), view.scope);
            tree.nodes[parent].fragment = true;
            Some(Box::new(Children::new(parent)))
        });
        member
            .nested
            .as_mut()
            .unwrap()
            .write(self.rt, self.tree, children);
        self.push(key, member);
    }

    fn member<T: 'static>(
        &mut self,
        key: &K,
        value: T,
        same: impl FnOnce(&T, &T) -> bool,
        group: bool,
        build: impl FnOnce(&mut Ui, Read<T>) -> Option<Box<Children<K>>>,
    ) -> Member<K> {
        if let Some(member) = self.take::<State<T>>(key, group) {
            let state = *member.input.downcast_ref::<State<T>>().unwrap();
            if !self.rt.peek(|rx| state.with(rx, |old| same(old, &value))) {
                let scope = self.tree.borrow().nodes[member.id].scope;
                self.rt
                    .run(scope, |cx| state.update(cx, |old| *old = value));
            }
            return member;
        }
        let (id, (state, nested)) =
            mount_child(self.rt, self.tree, self.children.parent, true, |ui| {
                let state = ui.state(value);
                (state, build(ui, state.read()))
            });
        Member {
            id,
            input: Box::new(state),
            nested,
        }
    }
}

struct Presented;

impl<K: Eq + Hash> Branch<'_, K> {
    pub fn node(
        &mut self,
        key: K,
        presentation: Presentation,
        configure: impl FnOnce(View<'_>, bool),
        children: impl FnOnce(&mut Branch<K>),
    ) {
        let previous = self.take::<Presented>(&key, true);
        let fresh = previous.is_none();
        let mut member = previous.unwrap_or_else(|| {
            let (id, ()) = mount_child(self.rt, self.tree, self.children.parent, false, |_| {});
            Member {
                id,
                input: Box::new(Presented),
                nested: Some(Box::new(Children::new(id))),
            }
        });
        let id = member.id;
        let (scope, custom_layout) = {
            let tree = self.tree.borrow();
            let node = &tree.nodes[id];
            (node.scope, node.layout.placed.is_some())
        };
        if !fresh {
            self.rt.clear_view_bindings(scope);
        }
        presentation.apply(&mut self.tree.borrow_mut(), id);
        configure(
            View {
                rt: self.rt,
                tree: self.tree.clone(),
                id,
                scope,
                refreshed: true,
            },
            fresh,
        );
        if custom_layout && self.tree.borrow().nodes[id].layout.placed.is_none() {
            self.tree.borrow_mut().structure = true;
        }
        member
            .nested
            .as_mut()
            .unwrap()
            .write(self.rt, self.tree, children);
        self.push(key, member);
    }
}
