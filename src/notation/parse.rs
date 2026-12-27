//! Parsing of type expressions in a typescript like syntax.
//!
//! **Note:** The parsers defined here are not optimized for performance.
//! When parsing many types, consider implementing caching of parsed types.
//!
//! **A note on references (`R`)** Parsers can produce type parameter references, so they are generic over any
//! [ParamTypeRef](crate::type_expr::ParamTypeRef). A ref free [NoRef](crate::type_expr::NoRef) expression can not be
//! parsed directly; parse into [ParamRef](crate::type_expr::ParamRef) and use
//! [try_into_concrete](crate::type_expr::TypeExpr::try_into_concrete).
#[cfg(test)]
use crate::type_expr::{ParameterizedTypeExpr, ScopedTypeExpr};
use crate::{
    demo_type::{DemoOperator, DemoType, SIUnit},
    nodety::node::TypeHints,
    scope::{LocalParamID, Scope, type_parameter::TypeParameter},
    r#type::Type,
    type_expr::{
        ConstructorParams, ParamRef, ParamTypeRef, ScopedTypeRef, TypeExpr,
        conditional::Conditional,
        mapped::Mapped,
        node_signature::{NodeSignature, port_types::PortTypes, type_parameters::TypeParameters},
    },
};
use nom::{
    IResult, Parser,
    branch::alt,
    bytes::complete::{is_not, tag},
    character::complete::{alpha1, alphanumeric1, char, digit1, multispace0, multispace1, space0, space1},
    combinator::{map, not, opt, recognize, value},
    error::ParseError as NomParseError,
    multi::{many0, many1, separated_list0, separated_list1},
    number::complete::double,
    sequence::{delimited, pair, separated_pair},
};
use nom::{multi::fold_many0, sequence::preceded};
use std::collections::{BTreeMap, BTreeSet};
use std::str::FromStr;

#[cfg(feature = "json-schema")]
use schemars::JsonSchema;
#[cfg(feature = "serde")]
use serde::{Deserialize, Serialize};
#[cfg(feature = "tsify")]
use tsify::Tsify;

/// Error returned when parsing a type expression or node signature fails.
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "camelCase"))]
#[cfg_attr(feature = "json-schema", derive(JsonSchema))]
#[cfg_attr(feature = "tsify", derive(Tsify))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParseError {
    /// Human-readable description of what went wrong.
    pub message: String,
    /// The unparsed input remaining when the error occurred.
    pub remaining: String,
    /// Byte offset into the original input where parsing failed.
    pub offset: usize,
}

impl std::fmt::Display for ParseError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "parse error at offset {}: {}", self.offset, self.message)
    }
}

impl std::error::Error for ParseError {}

impl ParseError {
    fn from_nom_err(original: &str, err: nom::Err<nom::error::Error<&str>>) -> Self {
        match &err {
            nom::Err::Error(e) | nom::Err::Failure(e) => {
                let remaining = e.input.to_string();
                let offset = original.len().saturating_sub(e.input.len());
                Self { message: format!("{:?}", e.code), remaining, offset }
            }
            nom::Err::Incomplete(_) => Self {
                message: "incomplete input".to_string(),
                remaining: original.to_string(),
                offset: original.len(),
            },
        }
    }
}

/// Trait for types that can be parsed from text notation (e.g. `"<T>(T) -> (T)"`).
pub trait ParsableType: Type {
    fn parse<R: ParamTypeRef>(input: &str) -> IResult<&str, TypeExpr<Self, R>>;

    fn parse_operator(input: &str) -> IResult<&str, Self::Operator> {
        Err(nom::Err::Error(nom::error::Error::new(input, nom::error::ErrorKind::Tag)))
    }
}

fn ws0<'a, O, E: NomParseError<&'a str>, F>(inner: F) -> impl Parser<&'a str, Output = O, Error = E>
where
    F: Parser<&'a str, Output = O, Error = E>,
{
    delimited(multispace0, inner, multispace0)
}

fn ws1<'a, O, E: NomParseError<&'a str>, F>(inner: F) -> impl Parser<&'a str, Output = O, Error = E>
where
    F: Parser<&'a str, Output = O, Error = E>,
{
    delimited(multispace1, inner, multispace1)
}

pub fn ident(input: &str) -> IResult<&str, &str> {
    alphanumeric1(input)
}

pub fn parse_type_parameter(input: &str) -> IResult<&str, (LocalParamID, bool)> {
    (
        opt(char('!')),
        alt((
            (char('#'), digit1).map(|(_, digits): (char, &str)| LocalParamID(digits.parse().unwrap())),
            ident.map(|ident| ident.into()),
        )),
    )
        .map(|(skip_infer, id)| (id, skip_infer.is_none()))
        .parse(input)
}

/// `=X`, `L..U` or an unbounded type expression.
///
/// `..` binds loosest and the bounds can't be bounded themselves, so `A | B..C | D` reads as
/// `(A | B)..(C | D)`. Parses the lower bound only once so that nested records stay linear.
pub fn parse_type_expr<T: ParsableType, R: ParamTypeRef>(input: &str) -> IResult<&str, TypeExpr<T, R>> {
    if let Ok((input, t)) = preceded(ws0(char('=')), parse_unbounded_type_expr::<T, R>).parse(input) {
        return Ok((input, TypeExpr::invariant(t)));
    }
    let (input, lower) = parse_unbounded_type_expr(input)?;
    match preceded(ws0(tag("..")), parse_unbounded_type_expr::<T, R>).parse(input) {
        Ok((input, upper)) => Ok((input, TypeExpr::bounded(lower, upper))),
        Err(_) => Ok((input, lower)),
    }
}

/// A conditional, whose parts may be conditionals too, or an expression that binds tighter.
fn parse_unbounded_type_expr<T: ParsableType, R: ParamTypeRef>(input: &str) -> IResult<&str, TypeExpr<T, R>> {
    let (input, t_test) = parse_operand_type_expr(input)?;
    let conditional = (
        // The whitespace before it is optional, because a record takes the whitespace after it.
        preceded((multispace0, tag("extends"), multispace1), parse_unbounded_type_expr),
        preceded(ws0(char('?')), parse_unbounded_type_expr),
        preceded(ws0(char(':')), parse_unbounded_type_expr),
    )
        .parse(input);

    match conditional {
        Ok((input, (t_test_bound, t_then, t_else))) => {
            Ok((input, Conditional { t_test, t_test_bound, t_then, t_else, infer: BTreeSet::new() }.into()))
        }
        Err(_) => Ok((input, t_test)),
    }
}

/// Parses the first operand only once and then looks at what follows it: trying each kind of expression from the start
/// would parse the operand once per kind, on every level of nesting.
fn parse_operand_type_expr<T: ParsableType, R: ParamTypeRef>(input: &str) -> IResult<&str, TypeExpr<T, R>> {
    let (input, first) = parse_atomic_type_expr::<T, R>(input)?;

    if let Ok((rest, unions)) = many1(preceded(ws0(char('|')), parse_atomic_type_expr)).parse(input) {
        return Ok((rest, unions.into_iter().fold(first, TypeExpr::union_with)));
    }

    if let Ok((rest, intersections)) = many1(preceded(ws0(char('&')), parse_atomic_type_expr)).parse(input) {
        return Ok((rest, intersections.into_iter().fold(first, TypeExpr::intersection_with)));
    }

    // Index accesses chain, so `a["x"]["y"]` nests left to right.
    if let Ok((rest, indices)) = many1(delimited(char('['), parse_type_expr, char(']'))).parse(input) {
        let index = |expr, index| TypeExpr::Index { expr: Box::new(expr), index: Box::new(index) };
        return Ok((rest, indices.into_iter().fold(first, index)));
    }

    if let Ok((rest, (operator, b))) = (ws0(T::parse_operator), parse_atomic_type_expr).parse(input) {
        return Ok((rest, TypeExpr::Operation { a: Box::new(first), operator, b: Box::new(b) }));
    }

    Ok((input, first))
}

pub fn parse_type_expr_union<T: ParsableType, R: ParamTypeRef>(input: &str) -> IResult<&str, TypeExpr<T, R>> {
    let (input, first) = parse_atomic_type_expr(input)?;
    let (input, rest) = many1(preceded(ws0(char('|')), parse_atomic_type_expr)).parse(input)?;
    Ok((input, rest.into_iter().fold(first, TypeExpr::union_with)))
}

fn parse_atomic_type_expr<T: ParsableType, R: ParamTypeRef>(input: &str) -> IResult<&str, TypeExpr<T, R>> {
    if !input.trim_start().starts_with('(') {
        return alt((
            parse_node_signature.map(TypeExpr::from),
            parse_mapped,
            T::parse,
            value(TypeExpr::Any, tag("Any")),
            value(TypeExpr::Never, tag("Never")),
            parse_keyof,
            parse_type_parameter.map(|(id, infer)| TypeExpr::param_with_infer(id, infer)),
        ))
        .parse(input);
    }

    // The inputs of a signature or an expression in brackets. Parsed only once for both, so that nested ones stay
    // linear.
    let ports = parse_port_list::<T, R>(input);
    if let Ok((after_ports, _)) = &ports
        && let Ok((rest, tail)) = parse_signature_tail(after_ports)
    {
        let (_, ports) = ports?;
        let (inputs, default_input_types) = ports.into_port_types();
        return Ok((rest, NodeSignature { inputs, default_input_types, ..tail }.into()));
    }
    if let Ok(custom) = T::parse(input) {
        return Ok(custom);
    }
    let (rest, ports) = ports?;
    match ports.into_brackets() {
        Some(expr) => Ok((rest, expr)),
        None => Err(nom::Err::Error(nom::error::Error::new(rest, nom::error::ErrorKind::Tag))),
    }
}

fn parse_sig_input_output<T: ParsableType, R: ParamTypeRef>(input: &str) -> IResult<&str, PortTypesWithDefaults<T, R>> {
    alt((
        value((TypeExpr::Any, BTreeMap::new()), tag("Any")),
        value((TypeExpr::Never, BTreeMap::new()), tag("Never")),
        parse_type_parameter.map(|(id, infer)| (TypeExpr::param_with_infer(id, infer), BTreeMap::new())),
        parse_port_list.map(PortList::into_port_types),
    ))
    .parse(input)
}

/// `{[K in keyof S]: V}`
fn parse_mapped<T: ParsableType, R: ParamTypeRef>(input: &str) -> IResult<&str, TypeExpr<T, R>> {
    (
        ws0(char('{')),
        ws0(char('[')),
        parse_type_parameter,
        ws1(tag("in")),
        ws0(tag("keyof ")),
        parse_atomic_type_expr,
        ws0(char(']')),
        ws0(char(':')),
        parse_type_expr,
        // No trailing whitespace, so that `{[K in keyof T]: V} extends ...` still parses as a conditional.
        preceded(multispace0, char('}')),
    )
        .map(|(_, _, (key_param, _), _, _, source, _, _, value, _)| {
            TypeExpr::Mapped(Box::new(Mapped { key_param, source, value }))
        })
        .parse(input)
}

fn parse_keyof<T: ParsableType, R: ParamTypeRef>(input: &str) -> IResult<&str, TypeExpr<T, R>> {
    (ws0(tag("keyof ")), parse_atomic_type_expr).map(|(_, expr)| TypeExpr::KeyOf(Box::new(expr))).parse(input)
}

fn parse_type_parameter_declaration<T: ParsableType, R: ParamTypeRef>(
    input: &str,
) -> IResult<&str, (LocalParamID, TypeParameter<T, R>)> {
    (
        // `rigid` followed by a parameter, so that a parameter named `rigid` still parses.
        opt((tag("rigid"), space1, not(alt((tag("extends"), tag("=")))))),
        parse_type_parameter,
        opt((space1, tag("extends"), space1, parse_type_expr)),
        opt((space0, tag("="), space0, parse_type_expr)),
    )
        .map(|(rigid, (param, _infer), bound, default)| {
            (
                param,
                TypeParameter {
                    bound: bound.map(|(_, _, _, bound)| bound),
                    default: default.map(|(_, _, _, default)| default),
                    rigid: rigid.is_some(),
                },
            )
        })
        .parse(input)
}

pub fn parse_type_parameter_declarations<T: ParsableType, R: ParamTypeRef>(
    input: &str,
) -> IResult<&str, TypeParameters<T, R>> {
    (char('<'), separated_list0(ws0(char(',')), parse_type_parameter_declaration), char('>'))
        .map(|(_, params, _)| params.into_iter().collect())
        .parse(input)
}

/// Port types and the default types of the ports.
type PortTypesWithDefaults<T, R> = (TypeExpr<T, R>, BTreeMap<usize, TypeExpr<T, R>>);

struct Port<'a, T: Type, R: ParamTypeRef> {
    label: Option<&'a str>,
    port_type: TypeExpr<T, R>,
    default: Option<TypeExpr<T, R>>,
}

/// `(A, b: B = C, ...D)`
struct PortList<'a, T: Type, R: ParamTypeRef> {
    ports: Vec<Port<'a, T, R>>,
    varg: Option<TypeExpr<T, R>>,
}

impl<T: Type, R: ParamTypeRef> PortList<'_, T, R> {
    fn into_port_types(self) -> PortTypesWithDefaults<T, R> {
        let mut ports = Vec::new();
        let mut default_types = BTreeMap::new();
        for (i, port) in self.ports.into_iter().enumerate() {
            ports.push(port.port_type);
            if let Some(default) = port.default {
                default_types.insert(i, default);
            }
        }
        (PortTypes { ports, varg: self.varg }.into(), default_types)
    }

    /// The expression if this reads as one in brackets, `(A)`.
    fn into_brackets(self) -> Option<TypeExpr<T, R>> {
        match (<[_; 1]>::try_from(self.ports).ok()?, self.varg) {
            ([Port { label: None, port_type, default: None }], None) => Some(port_type),
            _ => None,
        }
    }
}

fn parse_port_list<T: ParsableType, R: ParamTypeRef>(input: &str) -> IResult<&str, PortList<'_, T, R>> {
    let port = (
        opt((parse_identifier, ws0(char(':'))).map(|(label, _)| label)),
        parse_type_expr,
        opt(preceded(ws0(char('=')), parse_type_expr)),
    )
        .map(|(label, port_type, default)| Port { label, port_type, default });
    let variadic = || preceded(ws0(tag("...")), parse_type_expr);
    let end = || preceded(multispace0, char(')'));

    let (input, _) = ws0(char('(')).parse(input)?;
    if let Ok((input, _)) = end().parse(input) {
        return Ok((input, PortList { ports: vec![], varg: None }));
    }
    if input.starts_with("...") {
        return (variadic(), end()).map(|(varg, _)| PortList { ports: vec![], varg: Some(varg) }).parse(input);
    }
    (separated_list1(ws0(char(',')), port), opt(preceded(ws0(char(',')), variadic())), end())
        .map(|(ports, varg, _)| PortList { ports, varg })
        .parse(input)
}

/// What follows the inputs of a signature, as a signature without inputs and type parameters.
fn parse_signature_tail<T: ParsableType, R: ParamTypeRef>(input: &str) -> IResult<&str, NodeSignature<T, R>> {
    (
        preceded(ws0(tag("->")), parse_sig_input_output),
        opt(preceded(keyword("effects"), parse_effects)),
        opt(preceded(keyword("handles"), parse_effects)),
    )
        .map(|((outputs, _discarded_default_outputs), effects, handles)| NodeSignature {
            outputs,
            effects: effects.unwrap_or(TypeExpr::Never),
            handles: handles.unwrap_or(TypeExpr::Never),
            ..Default::default()
        })
        .parse(input)
}

fn parse_node_signature<T: ParsableType, R: ParamTypeRef>(input: &str) -> IResult<&str, NodeSignature<T, R>> {
    (opt(parse_type_parameter_declarations), preceded(space0, parse_sig_input_output), parse_signature_tail)
        .map(|(parameters, (inputs, default_input_types), tail)| NodeSignature {
            parameters: parameters.unwrap_or_default(),
            inputs,
            default_input_types,
            ..tail
        })
        .parse(input)
}

/// One or more effects in angle brackets, `<A> <B>`, which is the union `A | B`.
fn parse_effects<T: ParsableType, R: ParamTypeRef>(input: &str) -> IResult<&str, TypeExpr<T, R>> {
    let effect = || preceded(multispace0, delimited(char('<'), ws0(parse_type_expr), char('>')));
    let (input, first) = effect().parse(input)?;
    fold_many0(effect(), move || first.clone(), TypeExpr::union_with).parse(input)
}

/// Whitespace around keywords is optional because they are followed by `<`. Outputs written as a bare type parameter
/// still need a space, `() -> T effects <A>`, as `Teffects` would be one identifier.
fn keyword<'a>(keyword: &'static str) -> impl Parser<&'a str, Output = &'a str, Error = nom::error::Error<&'a str>> {
    preceded(multispace0, tag(keyword))
}

impl ParsableType for DemoType {
    fn parse<R: ParamTypeRef>(input: &str) -> IResult<&str, TypeExpr<Self, R>> {
        alt((
            value(TypeExpr::Type(DemoType::Integer), tag("Integer")),
            value(TypeExpr::Type(DemoType::Float), tag("Float")),
            value(TypeExpr::Type(DemoType::String(None)), tag("String")),
            value(TypeExpr::Type(DemoType::Boolean), tag("Boolean")),
            value(TypeExpr::Type(DemoType::Countable), tag("Countable")),
            value(TypeExpr::Type(DemoType::Comparable), tag("Comparable")),
            value(TypeExpr::Type(DemoType::Sortable), tag("Sortable")),
            value(TypeExpr::Type(DemoType::Unit), tag("Unit")),
            value(TypeExpr::Type(DemoType::AnySI), tag("AnySI")),
            value(TypeExpr::Type(DemoType::Nondeterministic), tag("Nondeterministic")),
            value(TypeExpr::Type(DemoType::Fallible), tag("Fallible")),
            recognize((opt(char('-')), digit1))
                .map_res(str::parse)
                .map(|literal| TypeExpr::Type(DemoType::IntegerLiteral(literal))),
            parse_quoted_string.map(|s| TypeExpr::Type(DemoType::String(Some(s)))),
            map(parse_si_unit, |(unit, scale)| TypeExpr::Type(DemoType::SI(unit, scale))),
            parse_array,
            parse_record.map(|parameters| TypeExpr::Constructor { inner: DemoType::Record, parameters }),
        ))
        .parse(input)
    }

    fn parse_operator(input: &str) -> IResult<&str, Self::Operator> {
        alt((
            value(DemoOperator::Multiplication, char('*')),
            value(DemoOperator::Division, char('/')),
            value(DemoOperator::Addition, char('+')),
            value(DemoOperator::Subtraction, char('-')),
        ))
        .parse(input)
    }
}

/// Parses SI type: `SI(scale, s, m, kg, a, k, mol, cd)` — scale first, then 7 exponents.
pub fn parse_si_unit(input: &str) -> IResult<&str, (SIUnit, f64)> {
    let (rest, (_, _, values, _)) =
        (tag("SI"), ws0(char('(')), separated_list0(ws0(char(',')), double), ws0(char(')'))).parse(input)?;
    if values.len() > 8 {
        return Err(nom::Err::Error(nom::error::Error::new(input, nom::error::ErrorKind::LengthValue)));
    }

    let scale = values.first().copied().unwrap_or(1.0);
    let unit = SIUnit {
        s: values.get(1).copied().unwrap_or(0.0).round() as i16,
        m: values.get(2).copied().unwrap_or(0.0).round() as i16,
        kg: values.get(3).copied().unwrap_or(0.0).round() as i16,
        a: values.get(4).copied().unwrap_or(0.0).round() as i16,
        k: values.get(5).copied().unwrap_or(0.0).round() as i16,
        mol: values.get(6).copied().unwrap_or(0.0).round() as i16,
        cd: values.get(7).copied().unwrap_or(0.0).round() as i16,
    };
    Ok((rest, (unit, scale)))
}

fn parse_array<R: ParamTypeRef>(input: &str) -> IResult<&str, TypeExpr<DemoType, R>> {
    (tag("Array"), opt((char('<'), parse_type_expr, char('>'))))
        .map(|(_, elements_type)| match elements_type {
            Some((_, elements_type, _)) => TypeExpr::Constructor {
                inner: DemoType::Array,
                parameters: [("elements_type".into(), elements_type)].into(),
            },
            None => TypeExpr::Type(DemoType::Array),
        })
        .parse(input)
}

fn parse_record_field_name(input: &str) -> IResult<&str, String> {
    alt((parse_quoted_string, parse_identifier.map(|s: &str| s.to_string()))).parse(input)
}

fn parse_identifier(input: &str) -> IResult<&str, &str> {
    recognize(pair(alt((alpha1, tag("_"))), many0(alt((alphanumeric1, tag("_"), tag("-")))))).parse(input)
}

pub fn parse_record<T: ParsableType, R: ParamTypeRef>(input: &str) -> IResult<&str, ConstructorParams<T, R>> {
    map(
        delimited(
            ws0(char('{')),
            separated_list0(ws0(char(',')), separated_pair(parse_record_field_name, ws0(char(':')), parse_type_expr)),
            ws0(char('}')),
        ),
        |parameters| parameters.into_iter().collect(),
    )
    .parse(input)
}

fn parse_escaped_char(input: &str) -> IResult<&str, char> {
    preceded(
        char('\\'),
        alt((
            value('\"', char('\"')),
            value('\\', char('\\')),
            value('\n', char('n')),
            value('\r', char('r')),
            value('\t', char('t')),
        )),
    )
    .parse(input)
}

pub fn parse_string_double(input: &str) -> IResult<&str, String> {
    fold_many0(
        alt((map(parse_escaped_char, |c| c.to_string()), map(is_not("\\\""), |s: &str| s.to_string()))),
        String::new,
        |mut acc, item| {
            acc.push_str(&item);
            acc
        },
    )
    .parse(input)
}

pub fn parse_string_single(input: &str) -> IResult<&str, String> {
    fold_many0(
        alt((map(parse_escaped_char, |c| c.to_string()), map(is_not("\\\'"), |s: &str| s.to_string()))),
        String::new,
        |mut acc, item| {
            acc.push_str(&item);
            acc
        },
    )
    .parse(input)
}

pub fn parse_quoted_string(input: &str) -> IResult<&str, String> {
    alt((
        delimited(char('\"'), parse_string_double, char('\"')),
        delimited(char('\''), parse_string_single, char('\'')),
    ))
    .parse(input)
}

/// Parses type hints (e.g. `T = Integer, U = String`). Used internally by [`TypeHints::from_str`].
fn parse_type_hints<T: ParsableType, R: ParamTypeRef>(s: &str) -> IResult<&str, TypeHints<T, R>> {
    separated_list0(ws0(char(',')), (parse_type_parameter, ws0(char('=')), parse_type_expr))
        .map(|items| items.into_iter().map(|((param, _infer), _, hint)| (param, hint)).collect::<TypeHints<T, R>>())
        .parse(s)
}

impl<T: ParsableType, R: ParamTypeRef> FromStr for TypeExpr<T, R> {
    type Err = ParseError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match parse_type_expr(s) {
            Ok((rest, expr)) => {
                if rest.trim().is_empty() {
                    Ok(expr)
                } else {
                    Err(ParseError {
                        message: format!("unexpected remaining input: {:?}", rest),
                        remaining: rest.to_string(),
                        offset: s.len() - rest.len(),
                    })
                }
            }
            Err(e) => Err(ParseError::from_nom_err(s, e)),
        }
    }
}

impl<T: ParsableType, R: ParamTypeRef> FromStr for NodeSignature<T, R> {
    type Err = ParseError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match parse_node_signature(s) {
            Ok((rest, sig)) => {
                if rest.trim().is_empty() {
                    Ok(sig)
                } else {
                    Err(ParseError {
                        message: format!("unexpected remaining input: {:?}", rest),
                        remaining: rest.to_string(),
                        offset: s.len() - rest.len(),
                    })
                }
            }
            Err(e) => Err(ParseError::from_nom_err(s, e)),
        }
    }
}

impl<T: ParsableType> FromStr for Scope<T> {
    type Err = ParseError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match parse_type_parameter_declarations::<T, ParamRef>(s) {
            Ok((rest, params)) => {
                if rest.trim().is_empty() {
                    let mut scope = Scope::new_root();
                    for (param_id, param) in params {
                        scope.define(
                            param_id,
                            <TypeParameter<T, ParamRef> as Into<TypeParameter<T, ScopedTypeRef<T>>>>::into(param),
                        );
                    }
                    Ok(scope)
                } else {
                    Err(ParseError {
                        message: format!("unexpected remaining input: {:?}", rest),
                        remaining: rest.to_string(),
                        offset: s.len() - rest.len(),
                    })
                }
            }
            Err(e) => Err(ParseError::from_nom_err(s, e)),
        }
    }
}

/// Parse the entire input as type parameters. Returns an error if parsing fails
/// or if any input remains after parsing.
impl<T: ParsableType, R: ParamTypeRef> FromStr for TypeParameters<T, R> {
    type Err = ParseError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match parse_type_parameter_declarations::<T, R>(s) {
            Ok((rest, params)) => {
                if rest.trim().is_empty() {
                    Ok(params)
                } else {
                    Err(ParseError {
                        message: format!("unexpected remaining input: {:?}", rest),
                        remaining: rest.to_string(),
                        offset: s.len() - rest.len(),
                    })
                }
            }
            Err(e) => Err(ParseError::from_nom_err(s, e)),
        }
    }
}

impl<T: ParsableType, R: ParamTypeRef> FromStr for TypeHints<T, R> {
    type Err = ParseError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match parse_type_hints::<T, R>(s) {
            Ok((rest, hints)) => {
                if rest.trim().is_empty() {
                    Ok(hints)
                } else {
                    Err(ParseError {
                        message: format!("unexpected remaining input: {:?}", rest),
                        remaining: rest.to_string(),
                        offset: s.len() - rest.len(),
                    })
                }
            }
            Err(e) => Err(ParseError::from_nom_err(s, e)),
        }
    }
}

/// Shorthand for tests.
#[cfg(test)]
#[track_caller]
pub(crate) fn sig(input: &str) -> NodeSignature<DemoType, ScopedTypeRef<DemoType>> {
    NodeSignature::from_str(input).expect(&format!("Failed to parse {input}"))
}

/// Shorthand for tests.
#[cfg(test)]
#[track_caller]
#[allow(dead_code)]
pub(crate) fn sig_u(input: &str) -> NodeSignature<DemoType, ParamRef> {
    NodeSignature::from_str(input).expect(&format!("Failed to parse {input}"))
}

/// Shorthand for tests.
#[cfg(test)]
#[track_caller]
pub(crate) fn expr(input: &str) -> ScopedTypeExpr<DemoType> {
    TypeExpr::<DemoType, ScopedTypeRef<DemoType>>::from_str(input).expect(&format!("Failed to parse {input}"))
}

/// Shorthand for tests.
#[cfg(test)]
#[track_caller]
pub(crate) fn expr_u(input: &str) -> ParameterizedTypeExpr<DemoType> {
    TypeExpr::<DemoType, ParamRef>::from_str(input).expect(&format!("Failed to parse {input}"))
}

/// Shorthand for tests.
#[cfg(test)]
#[track_caller]
pub(crate) fn scope(input: &str) -> Scope<DemoType> {
    Scope::from_str(input).expect(&format!("Failed to parse scope {input}"))
}

#[cfg(test)]
pub mod test {
    use crate::notation::parse::parse_identifier;

    #[test]
    fn test_parse_identifier() {
        assert_eq!((" ef", "_ab-cd-1"), parse_identifier("_ab-cd-1 ef").unwrap());
        assert!(parse_identifier("").is_err());
    }
}
