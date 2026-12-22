use async_graphql::{InputValueError, InputValueResult, Number, Scalar, ScalarType, Value};

/// A whole number that can need up to 64 bits, sent as a plain JSON number.
///
/// GraphQL's own `Int` ends at 2,147,483,647, which is too small for a moment in
/// milliseconds, a size in bytes or a counter that only grows. Output fields of those
/// kinds use this type instead of a bare `u64` or `i64`, which async-graphql would
/// announce as `Int`. Lengths and positions within one title, counts of things and
/// durations of settings stay `Int`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[derive(serde::Serialize, serde::Deserialize)]
#[serde(transparent)]
pub struct Long<T = u64>(pub T);

impl<T> From<T> for Long<T> {
    fn from(value: T) -> Self {
        Self(value)
    }
}

impl<T: PartialEq> PartialEq<T> for Long<T> {
    fn eq(&self, other: &T) -> bool {
        self.0 == *other
    }
}

/// The schema keeps one check for the name `Long`, from whichever type below it meets
/// first, so this has to fit both. `parse` then refuses what its own type cannot hold.
fn is_whole(value: &Value) -> bool {
    matches!(value, Value::Number(number) if number.is_i64() || number.is_u64())
}

/// A whole number of up to 64 bits, sent as a plain JSON number. Used for moments
/// (milliseconds since 1970-01-01 UTC), sizes in bytes and other values that do not
/// fit the 32 bits of `Int`.
#[Scalar(name = "Long")]
impl ScalarType for Long<u64> {
    fn parse(value: Value) -> InputValueResult<Self> {
        match value {
            Value::Number(number) => number
                .as_u64()
                .map(Self)
                .ok_or_else(|| InputValueError::from("Invalid number")),
            _ => Err(InputValueError::expected_type(value)),
        }
    }

    fn is_valid(value: &Value) -> bool {
        is_whole(value)
    }

    fn to_value(&self) -> Value {
        Value::Number(Number::from(self.0))
    }
}

/// A whole number of up to 64 bits, sent as a plain JSON number. Used for moments
/// (milliseconds since 1970-01-01 UTC), sizes in bytes and other values that do not
/// fit the 32 bits of `Int`.
#[Scalar(name = "Long")]
impl ScalarType for Long<i64> {
    fn parse(value: Value) -> InputValueResult<Self> {
        match value {
            Value::Number(number) => number
                .as_i64()
                .map(Self)
                .ok_or_else(|| InputValueError::from("Invalid number")),
            _ => Err(InputValueError::expected_type(value)),
        }
    }

    fn is_valid(value: &Value) -> bool {
        is_whole(value)
    }

    fn to_value(&self) -> Value {
        Value::Number(Number::from(self.0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use async_graphql::{EmptyMutation, EmptySubscription, Object, Request, Schema, Variables};
    use serde_json::json;

    struct Echo;
    #[Object]
    impl Echo {
        async fn unsigned(&self, value: Long) -> Long {
            value
        }
        async fn signed(&self, value: Option<Long<i64>>) -> Option<Long<i64>> {
            value
        }
    }

    #[tokio::test]
    async fn long_numbers_travel_as_plain_json_numbers() {
        let schema = Schema::new(Echo, EmptyMutation, EmptySubscription);
        assert!(schema.sdl().contains("unsigned(value: Long!): Long!"));
        assert!(schema.sdl().contains("signed(value: Long): Long\n"));
        let request = Request::new(
            "query($u: Long!, $i: Long) { a: unsigned(value: $u) b: unsigned(value: 7) c: signed(value: $i) d: signed(value: -8) e: signed }",
        )
        .variables(Variables::from_json(json!({"u": u64::MAX, "i": i64::MIN})));
        let answer = schema.execute(request).await;
        assert!(answer.errors.is_empty(), "{:?}", answer.errors);
        assert_eq!(
            serde_json::to_string(&answer.data).unwrap(),
            r#"{"a":18446744073709551615,"b":7,"c":-9223372036854775808,"d":-8,"e":null}"#
        );
    }

    #[tokio::test]
    async fn other_values_are_refused() {
        let schema = Schema::new(Echo, EmptyMutation, EmptySubscription);
        for query in [
            "{ unsigned(value: -1) }",
            "{ unsigned(value: 1.5) }",
            "{ signed(value: 9223372036854775808) }",
            "{ unsigned(value: \"1\") }",
            "{ signed(value: true) }",
        ] {
            assert!(!schema.execute(query).await.errors.is_empty(), "{query}");
        }
    }
}
