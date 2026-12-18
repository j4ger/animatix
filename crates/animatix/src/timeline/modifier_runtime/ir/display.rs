use std::fmt;

use super::types::{CompiledExpr, ModifierIrProgram, ModifierIrStmt};

impl fmt::Display for ModifierIrProgram {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for stmt in &self.statements {
            writeln!(f, "{}", DisplayStmt(stmt))?;
        }
        Ok(())
    }
}

struct DisplayStmt<'a>(&'a ModifierIrStmt);

impl fmt::Display for DisplayStmt<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.0 {
            ModifierIrStmt::Assign {
                target_key,
                property,
                value,
                ..
            } => write!(f, "assign {}.{} = {}", target_key, property, DisplayExpr(value)),
            ModifierIrStmt::Let { name, value } => {
                write!(f, "let {} = {}", name, DisplayExpr(value))
            },
            ModifierIrStmt::If {
                condition,
                then_branch,
                else_branch,
            } => {
                write!(f, "if {} {{ ", DisplayExpr(condition))?;
                for (idx, stmt) in then_branch.iter().enumerate() {
                    if idx > 0 {
                        write!(f, "; ")?;
                    }
                    write!(f, "{}", DisplayStmt(stmt))?;
                }
                write!(f, " }}")?;
                if !else_branch.is_empty() {
                    write!(f, " else {{ ")?;
                    for (idx, stmt) in else_branch.iter().enumerate() {
                        if idx > 0 {
                            write!(f, "; ")?;
                        }
                        write!(f, "{}", DisplayStmt(stmt))?;
                    }
                    write!(f, " }}")?;
                }
                Ok(())
            },
            ModifierIrStmt::For {
                var,
                index_var,
                iterable,
                body,
            } => {
                if let Some(iv) = index_var {
                    write!(f, "for {}, {} in {} {{ ", var, iv, DisplayCompiledExpr(iterable))?;
                } else {
                    write!(f, "for {} in {} {{ ", var, DisplayCompiledExpr(iterable))?;
                }
                for (idx, stmt) in body.iter().enumerate() {
                    if idx > 0 {
                        write!(f, "; ")?;
                    }
                    write!(f, "{}", DisplayStmt(stmt))?;
                }
                write!(f, " }}")
            },
            ModifierIrStmt::AssignIndexed {
                base,
                index_position,
                index: _,
                property,
                value,
            } => {
                write!(f, "assign ")?;
                for (position, segment) in base.split('.').enumerate() {
                    if position > 0 {
                        write!(f, ".")?;
                    }
                    if position == *index_position {
                        write!(f, "{segment}[<expr>]")?;
                    } else {
                        write!(f, "{segment}")?;
                    }
                }
                write!(f, ".{} = {}", property, DisplayExpr(value))
            },
            ModifierIrStmt::Noop => write!(f, "noop"),
        }
    }
}

struct DisplayExpr<'a>(&'a CompiledExpr);

impl fmt::Display for DisplayExpr<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", DisplayCompiledExpr(self.0))
    }
}

struct DisplayCompiledExpr<'a>(&'a CompiledExpr);

impl fmt::Display for DisplayCompiledExpr<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.0 {
            CompiledExpr::Const(value) => write!(f, "const({value:?})"),
            CompiledExpr::LoadEnv(name) => write!(f, "load({name})"),
            CompiledExpr::ModifierLocal(slot, name) => write!(f, "local({slot}, {name})"),
            CompiledExpr::Field(base, name) => {
                write!(f, "{}.{}", DisplayCompiledExpr(base), name)
            },
            CompiledExpr::MakeVec(items) => {
                write!(f, "vec(")?;
                for (idx, item) in items.iter().enumerate() {
                    if idx > 0 {
                        write!(f, ", ")?;
                    }
                    write!(f, "{}", DisplayCompiledExpr(item))?;
                }
                write!(f, ")")
            },
            CompiledExpr::MakeList(items) => {
                write!(f, "vec(")?;
                for (idx, item) in items.iter().enumerate() {
                    if idx > 0 {
                        write!(f, ", ")?;
                    }
                    write!(f, "{}", DisplayCompiledExpr(item))?;
                }
                write!(f, ")")
            },
            CompiledExpr::Unary(op, expr) => {
                write!(f, "({op:?} {})", DisplayCompiledExpr(expr))
            },
            CompiledExpr::Binary(left, op, right) => {
                write!(f, "({} {op:?} {})", DisplayCompiledExpr(left), DisplayCompiledExpr(right))
            },
            CompiledExpr::Select(cond, then_expr, else_expr) => write!(
                f,
                "if {} then {} else {}",
                DisplayCompiledExpr(cond),
                DisplayCompiledExpr(then_expr),
                DisplayCompiledExpr(else_expr)
            ),
            CompiledExpr::CallBuiltin(name, args) => {
                write!(f, "{name:?}(")?;
                for (idx, arg) in args.iter().enumerate() {
                    if idx > 0 {
                        write!(f, ", ")?;
                    }
                    write!(f, "{}", DisplayCompiledExpr(arg))?;
                }
                write!(f, ")")
            },
            CompiledExpr::CallNamed(name, args) => {
                write!(f, "{name}(")?;
                for (idx, (arg_name, arg)) in args.iter().enumerate() {
                    if idx > 0 {
                        write!(f, ", ")?;
                    }
                    if let Some(arg_name) = arg_name {
                        write!(f, "{arg_name}: ")?;
                    }
                    write!(f, "{}", DisplayCompiledExpr(arg))?;
                }
                write!(f, ")")
            },
            CompiledExpr::CallMember(receiver, name, args) => {
                write!(f, "{}.{name}(", DisplayCompiledExpr(receiver))?;
                for (idx, (arg_name, arg)) in args.iter().enumerate() {
                    if idx > 0 {
                        write!(f, ", ")?;
                    }
                    if let Some(arg_name) = arg_name {
                        write!(f, "{arg_name}: ")?;
                    }
                    write!(f, "{}", DisplayCompiledExpr(arg))?;
                }
                write!(f, ")")
            },
            CompiledExpr::CallValue(callee, args) => {
                write!(f, "{}(", DisplayCompiledExpr(callee))?;
                for (idx, (arg_name, arg)) in args.iter().enumerate() {
                    if idx > 0 {
                        write!(f, ", ")?;
                    }
                    if let Some(arg_name) = arg_name {
                        write!(f, "{arg_name}: ")?;
                    }
                    write!(f, "{}", DisplayCompiledExpr(arg))?;
                }
                write!(f, ")")
            },
            CompiledExpr::Timeline(_) => write!(f, "timeline-plan"),
            CompiledExpr::SequencePlan(_) => write!(f, "sequence-plan"),
            CompiledExpr::StaggerPlan(..) => write!(f, "stagger-plan"),
            CompiledExpr::Index(container, index) => {
                write!(f, "{}[{}]", DisplayCompiledExpr(container), DisplayCompiledExpr(index))
            },
            CompiledExpr::Closure(params, _body, _) => {
                write!(f, "closure({:?})", params)
            },
            CompiledExpr::PropRef { label, prop } => write!(f, "&{label}.{prop}"),
            CompiledExpr::LetChain(bindings, _tail) => {
                let names: Vec<&String> = bindings.iter().map(|(n, _)| n).collect();
                write!(f, "let-chain({:?})", names)
            },
            CompiledExpr::Construct(name, fields) => {
                write!(f, "{name}{{")?;
                for (idx, (field, expr)) in fields.iter().enumerate() {
                    if idx > 0 {
                        write!(f, ", ")?;
                    }
                    write!(f, "{field}: {}", DisplayCompiledExpr(expr))?;
                }
                write!(f, "}}")
            },
            CompiledExpr::AnchorLookup { actor, anchor } => {
                write!(f, "anchor({}.{})", actor, anchor.as_str())
            },
        }
    }
}
