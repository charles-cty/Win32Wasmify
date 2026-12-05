//! Structured Zig syntax and its printer. Compiler passes construct syntax
//! nodes; only this printer writes source tokens.

use std::fmt::{self, Write};

use num_bigint::BigInt;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Type {
    Bool,
    Unsigned(u32),
    Signed(u32),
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
    Constant {
        name: String,
        ty: Type,
        value: Expression,
    },
    Discard(Expression),
    Return(Expression),
}

#[derive(Clone, Debug)]
pub struct Function {
    pub name: String,
    pub exported: bool,
    pub parameters: Vec<(String, Type)>,
    pub result: Type,
    pub body: Vec<Statement>,
}

#[derive(Clone, Debug, Default)]
pub struct Module {
    pub bindings: Vec<Binding>,
    pub functions: Vec<Function>,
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
            type_(f, &function.result)?;
            f.write_str(" {\n")?;
            for statement in &function.body {
                f.write_str("    ")?;
                match statement {
                    Statement::Constant { name, ty, value } => {
                        f.write_str("const ")?;
                        identifier(f, name)?;
                        f.write_str(": ")?;
                        type_(f, ty)?;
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
                }
                f.write_str(";\n")?;
            }
            f.write_str("}\n\n")?;
        }
        Ok(())
    }
}

fn identifier(f: &mut fmt::Formatter<'_>, name: &str) -> fmt::Result {
    // Compiler-created identifiers use one alphabet and never contain keywords.
    if name.is_empty()
        || !name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
        || name.as_bytes()[0].is_ascii_digit()
    {
        return Err(fmt::Error);
    }
    f.write_str(name)
}

fn type_(f: &mut fmt::Formatter<'_>, ty: &Type) -> fmt::Result {
    match ty {
        Type::Bool => f.write_str("bool"),
        Type::Unsigned(width) => write!(f, "u{width}"),
        Type::Signed(width) => write!(f, "i{width}"),
    }
}

fn expression(f: &mut fmt::Formatter<'_>, value: &Expression) -> fmt::Result {
    match value {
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
