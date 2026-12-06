//! Structured Zig syntax and its printer. Compiler passes construct syntax
//! nodes; only this printer writes source tokens.

use std::fmt::{self, Write};

use num_bigint::BigInt;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Type {
    Void,
    Tuple(Vec<Type>),
    Named(Vec<String>),
    Pointer(Box<Type>),
    ConstPointer(Box<Type>),
    ErrorUnion(Box<Type>, Box<Type>),
    Bool,
    Unsigned(u32),
    Signed(u32),
    Slice(Box<Type>),
    Array(usize, Box<Type>),
    Any,
    Meta,
}

#[derive(Clone, Debug)]
pub enum Container {
    Struct,
    Union,
    Enum,
}

#[derive(Clone, Copy, Debug)]
pub enum Binary {
    Add,
    Subtract,
    Multiply,
    And,
    Or,
    Xor,
    Equal,
    Less,
    LessEqual,
    Greater,
    GreaterEqual,
    BoolAnd,
    BoolOr,
    ShiftLeft,
    ShiftRight,
}

#[derive(Clone, Debug)]
pub enum Expression {
    Container(Container, Vec<(String, Option<Type>)>),
    Undefined,
    Null,
    EnumLiteral(String),
    AddressOf(Box<Expression>),
    Dereference(Box<Expression>),
    Index(Box<Expression>, Box<Expression>),
    Block {
        label: String,
        body: Vec<Statement>,
        result: Box<Expression>,
    },
    Tuple(Vec<Expression>),
    Struct(Vec<(String, Expression)>),
    Identifier(String),
    String(String),
    Integer(BigInt),
    Bool(bool),
    Type(Type),
    Builtin(&'static str, Vec<Expression>),
    Call(Box<Expression>, Vec<Expression>),
    Member(Box<Expression>, String),
    Binary(Binary, Box<Expression>, Box<Expression>),
    BoolNot(Box<Expression>),
    BitNot(Box<Expression>),
    Select(Box<Expression>, Box<Expression>, Box<Expression>),
    Try(Box<Expression>),
}

impl Expression {
    pub fn binary(op: Binary, left: Self, right: Self) -> Self {
        Self::Binary(op, Box::new(left), Box::new(right))
    }
    pub fn as_type(self, ty: Type) -> Self {
        Self::Builtin("as", vec![Self::Type(ty), self])
    }
    pub fn cast(self, ty: Type) -> Self {
        Self::Builtin("intCast", vec![self]).as_type(ty)
    }
}

#[derive(Clone, Debug)]
pub enum Statement {
    Store {
        target: Expression,
        value: Expression,
    },
    Fail(String),
    Unreachable,
    Constant {
        name: String,
        ty: Type,
        value: Expression,
    },
    Variable {
        name: String,
        ty: Type,
        value: Expression,
    },
    Assign {
        name: String,
        value: Expression,
    },
    Discard(Expression),
    Return(Expression),
    ReturnVoid,
    Evaluate(Expression),
    If {
        condition: Expression,
        body: Vec<Statement>,
    },
    While {
        condition: Expression,
        body: Vec<Statement>,
    },
    Switch {
        value: Expression,
        arms: Vec<(Option<Expression>, Vec<Statement>)>,
    },
    LabelledSwitch {
        label: String,
        value: Expression,
        arms: Vec<(Option<Expression>, Vec<Statement>)>,
    },
    Continue {
        label: String,
        value: Expression,
    },
    TailCall {
        function: String,
        arguments: Vec<Expression>,
    },
}

#[derive(Clone, Debug)]
pub struct Function {
    pub name: String,
    pub exported: bool,
    pub c_calling_convention: bool,
    pub parameters: Vec<(String, Type)>,
    pub result: Type,
    pub body: Vec<Statement>,
}

#[derive(Clone, Debug, Default)]
pub struct Module {
    pub bindings: Vec<Binding>,
    pub functions: Vec<Function>,
    pub external_functions: Vec<Function>,
    pub comptime: Vec<Statement>,
}

#[derive(Clone, Debug)]
pub struct Binding {
    pub name: String,
    pub public: bool,
    pub value: Expression,
}

impl fmt::Display for Module {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for binding in &self.bindings {
            if binding.public {
                f.write_str("pub ")?;
            }
            f.write_str("const ")?;
            identifier(f, &binding.name)?;
            f.write_str(" = ")?;
            expression(f, &binding.value)?;
            f.write_str(";\n")?;
        }
        for function in &self.functions {
            if function.exported {
                f.write_str("export ")?;
            }
            f.write_str("fn ")?;
            identifier(f, &function.name)?;
            f.write_char('(')?;
            for (index, (name, ty)) in function.parameters.iter().enumerate() {
                if index != 0 {
                    f.write_str(", ")?;
                }
                identifier(f, name)?;
                f.write_str(": ")?;
                type_(f, ty)?;
            }
            f.write_str(") ")?;
            if function.c_calling_convention {
                f.write_str("callconv(.c) ")?;
            }
            type_(f, &function.result)?;
            f.write_str(" {\n")?;
            statements(f, &function.body, 1)?;
            f.write_str("}\n\n")?;
        }
        for function in &self.external_functions {
            f.write_str("extern fn ")?;
            identifier(f, &function.name)?;
            f.write_char('(')?;
            for (index, (name, ty)) in function.parameters.iter().enumerate() {
                if index != 0 {
                    f.write_str(", ")?;
                }
                identifier(f, name)?;
                f.write_str(": ")?;
                type_(f, ty)?;
            }
            f.write_str(") ")?;
            type_(f, &function.result)?;
            f.write_str(";\n")?;
        }
        if !self.comptime.is_empty() {
            f.write_str("comptime {\n")?;
            statements(f, &self.comptime, 1)?;
            f.write_str("}\n")?;
        }
        Ok(())
    }
}

fn statements(f: &mut fmt::Formatter<'_>, body: &[Statement], level: usize) -> fmt::Result {
    for statement in body {
        for _ in 0..level {
            f.write_str("    ")?;
        }
        match statement {
            Statement::Store { target, value } => {
                expression(f, target)?;
                f.write_str(" = ")?;
                expression(f, value)?;
            }
            Statement::Fail(name) => {
                f.write_str("return error.")?;
                identifier(f, name)?;
            }
            Statement::Unreachable => f.write_str("unreachable")?,
            Statement::Constant { name, ty, value } | Statement::Variable { name, ty, value } => {
                f.write_str(if matches!(statement, Statement::Variable { .. }) {
                    "var "
                } else {
                    "const "
                })?;
                identifier(f, name)?;
                f.write_str(": ")?;
                type_(f, ty)?;
                f.write_str(" = ")?;
                expression(f, value)?;
            }
            Statement::Assign { name, value } => {
                identifier(f, name)?;
                f.write_str(" = ")?;
                expression(f, value)?;
            }
            Statement::Discard(value) => {
                f.write_str("_ = ")?;
                expression(f, value)?;
            }
            Statement::Return(value) => {
                f.write_str("return ")?;
                expression(f, value)?;
            }
            Statement::ReturnVoid => f.write_str("return")?,
            Statement::Evaluate(value) => expression(f, value)?,
            Statement::If { condition, body } | Statement::While { condition, body } => {
                f.write_str(if matches!(statement, Statement::While { .. }) {
                    "while ("
                } else {
                    "if ("
                })?;
                expression(f, condition)?;
                f.write_str(") {\n")?;
                statements(f, body, level + 1)?;
                for _ in 0..level {
                    f.write_str("    ")?;
                }
                f.write_str("}\n")?;
                continue;
            }
            Statement::Switch { value, arms } | Statement::LabelledSwitch { value, arms, .. } => {
                if let Statement::LabelledSwitch { label, .. } = statement {
                    identifier(f, label)?;
                    f.write_str(": ")?;
                }
                f.write_str("switch (")?;
                expression(f, value)?;
                f.write_str(") {\n")?;
                for (key, body) in arms {
                    for _ in 0..level + 1 {
                        f.write_str("    ")?;
                    }
                    if let Some(key) = key {
                        expression(f, key)?;
                    } else {
                        f.write_str("else")?;
                    }
                    f.write_str(" => {\n")?;
                    statements(f, body, level + 2)?;
                    for _ in 0..level + 1 {
                        f.write_str("    ")?;
                    }
                    f.write_str("},\n")?;
                }
                for _ in 0..level {
                    f.write_str("    ")?;
                }
                f.write_str("}\n")?;
                continue;
            }
            Statement::Continue { label, value } => {
                f.write_str("continue :")?;
                identifier(f, label)?;
                f.write_char(' ')?;
                expression(f, value)?;
            }
            Statement::TailCall {
                function,
                arguments,
            } => {
                f.write_str("return @call(.always_tail, ")?;
                identifier(f, function)?;
                f.write_str(", ")?;
                expression(f, &Expression::Tuple(arguments.clone()))?;
                f.write_char(')')?;
            }
        }
        f.write_str(";\n")?;
    }
    Ok(())
}

fn identifier(f: &mut fmt::Formatter<'_>, name: &str) -> fmt::Result {
    if name.is_empty()
        || !name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
        || name.as_bytes()[0].is_ascii_digit()
    {
        f.write_str("@")?;
        return expression(f, &Expression::String(name.into()));
    }
    f.write_str(name)
}

fn type_(f: &mut fmt::Formatter<'_>, ty: &Type) -> fmt::Result {
    match ty {
        Type::Any => f.write_str("anytype"),
        Type::Meta => f.write_str("type"),
        Type::Slice(child) => {
            f.write_str("[]const ")?;
            type_(f, child)
        }
        Type::Array(length, child) => {
            write!(f, "[{length}]")?;
            type_(f, child)
        }
        Type::Void => f.write_str("void"),
        Type::Tuple(fields) => {
            f.write_str("struct {")?;
            for field in fields {
                type_(f, field)?;
                f.write_str(", ")?;
            }
            f.write_char('}')
        }
        Type::Named(path) => {
            for (index, part) in path.iter().enumerate() {
                if index != 0 {
                    f.write_char('.')?;
                }
                identifier(f, part)?;
            }
            Ok(())
        }
        Type::Pointer(child) => {
            f.write_char('*')?;
            type_(f, child)
        }
        Type::ConstPointer(child) => {
            f.write_str("*const ")?;
            type_(f, child)
        }
        Type::ErrorUnion(errors, payload) => {
            type_(f, errors)?;
            f.write_char('!')?;
            type_(f, payload)
        }
        Type::Bool => f.write_str("bool"),
        Type::Unsigned(width) => write!(f, "u{width}"),
        Type::Signed(width) => write!(f, "i{width}"),
    }
}

fn expression(f: &mut fmt::Formatter<'_>, value: &Expression) -> fmt::Result {
    match value {
        Expression::Container(kind, fields) => {
            f.write_str(match kind {
                Container::Struct => "struct {\n",
                Container::Union => "union(enum) {\n",
                Container::Enum => "enum {\n",
            })?;
            for (name, ty) in fields {
                f.write_str("    ")?;
                identifier(f, name)?;
                if let Some(ty) = ty {
                    f.write_str(": ")?;
                    type_(f, ty)?;
                }
                f.write_str(",\n")?;
            }
            f.write_str("}")
        }
        Expression::Undefined => f.write_str("undefined"),
        Expression::Null => f.write_str("null"),
        Expression::EnumLiteral(name) => {
            f.write_char('.')?;
            identifier(f, name)
        }
        Expression::AddressOf(value) => {
            f.write_char('&')?;
            expression(f, value)
        }
        Expression::Dereference(value) => {
            expression(f, value)?;
            f.write_str(".*")
        }
        Expression::Index(value, index) => {
            expression(f, value)?;
            f.write_char('[')?;
            expression(f, index)?;
            f.write_char(']')
        }
        Expression::Try(value) => {
            f.write_str("try ")?;
            expression(f, value)
        }
        Expression::Block {
            label,
            body,
            result,
        } => {
            identifier(f, label)?;
            f.write_str(": {\n")?;
            statements(f, body, 1)?;
            f.write_str("    break :")?;
            identifier(f, label)?;
            f.write_char(' ')?;
            expression(f, result)?;
            f.write_str(";\n}")
        }
        Expression::Struct(fields) => {
            f.write_str(".{")?;
            for (index, (name, value)) in fields.iter().enumerate() {
                if index != 0 {
                    f.write_str(", ")?;
                }
                f.write_char('.')?;
                identifier(f, name)?;
                f.write_str(" = ")?;
                expression(f, value)?;
            }
            f.write_char('}')
        }
        Expression::Tuple(values) => {
            f.write_str(".{")?;
            let multiline = values.len() > 8;
            if multiline {
                f.write_char('\n')?;
            }
            for (index, value) in values.iter().enumerate() {
                if multiline {
                    f.write_str("    ")?;
                } else if index != 0 {
                    f.write_str(", ")?;
                }
                expression(f, value)?;
                if multiline {
                    f.write_str(",\n")?;
                }
            }
            f.write_char('}')
        }
        Expression::Identifier(name) => identifier(f, name),
        Expression::String(string) => {
            f.write_char('"')?;
            for byte in string.bytes() {
                match byte {
                    b'"' => f.write_str("\\\"")?,
                    b'\\' => f.write_str("\\\\")?,
                    32..=126 => f.write_char(char::from(byte))?,
                    byte => write!(f, "\\x{byte:02x}")?,
                }
            }
            f.write_char('"')
        }
        Expression::Integer(value) => write!(f, "{value}"),
        Expression::Bool(value) => f.write_str(if *value { "true" } else { "false" }),
        Expression::Type(ty) => type_(f, ty),
        Expression::Builtin(name, arguments) => {
            f.write_char('@')?;
            f.write_str(name)?;
            f.write_char('(')?;
            for (index, argument) in arguments.iter().enumerate() {
                if index > 0 {
                    f.write_str(", ")?;
                }
                expression(f, argument)?;
            }
            f.write_char(')')
        }
        Expression::Call(function, arguments) => {
            expression(f, function)?;
            f.write_char('(')?;
            for (index, argument) in arguments.iter().enumerate() {
                if index > 0 {
                    f.write_str(", ")?;
                }
                expression(f, argument)?;
            }
            f.write_char(')')
        }
        Expression::Member(base, name) => {
            expression(f, base)?;
            f.write_char('.')?;
            identifier(f, name)
        }
        Expression::Binary(op, left, right) => {
            f.write_char('(')?;
            expression(f, left)?;
            f.write_str(match op {
                Binary::Add => " + ",
                Binary::Subtract => " - ",
                Binary::Multiply => " * ",
                Binary::And => " & ",
                Binary::Or => " | ",
                Binary::Xor => " ^ ",
                Binary::Equal => " == ",
                Binary::Less => " < ",
                Binary::LessEqual => " <= ",
                Binary::Greater => " > ",
                Binary::GreaterEqual => " >= ",
                Binary::BoolAnd => " and ",
                Binary::BoolOr => " or ",
                Binary::ShiftLeft => " << ",
                Binary::ShiftRight => " >> ",
            })?;
            expression(f, right)?;
            f.write_char(')')
        }
        Expression::BoolNot(value) => {
            f.write_str("!(")?;
            expression(f, value)?;
            f.write_char(')')
        }
        Expression::BitNot(value) => {
            f.write_str("~(")?;
            expression(f, value)?;
            f.write_char(')')
        }
        Expression::Select(condition, when_true, when_false) => {
            f.write_str("(if (")?;
            expression(f, condition)?;
            f.write_str(") ")?;
            expression(f, when_true)?;
            f.write_str(" else ")?;
            expression(f, when_false)?;
            f.write_char(')')
        }
    }
}
