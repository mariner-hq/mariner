//! WriteActor handlers — generic.

use super::*;

impl WriteActor {
    /// Push a `SqlValue` as a bind parameter on a `QueryBuilder`.
    /// `push_bind` adds both the `?` placeholder and the value.
    pub(super) fn bind_value(qb: &mut sqlx::QueryBuilder<sqlx::Sqlite>, v: &SqlValue) {
        match v {
            SqlValue::Text(s) => qb.push_bind(s.as_str()),
            SqlValue::Integer(i) => qb.push_bind(*i),
            SqlValue::Null => qb.push_bind(None::<&str>),
            SqlValue::Real(f) => qb.push_bind(*f),
        };
    }
    pub(super) async fn execute_generic_insert(
        &mut self,
        table: TableName,
        columns: &[&str],
        values: &[SqlValue],
    ) -> Result<u64, WriteError> {
        if columns.len() != values.len() {
            return Err(WriteError::InvalidCommand(format!(
                "insert into {} has {} columns but {} values",
                table.as_str(),
                columns.len(),
                values.len()
            )));
        }
        if columns.is_empty() {
            return Err(WriteError::InvalidCommand(format!(
                "insert into {} requires at least one column",
                table.as_str()
            )));
        }
        let mut qb = sqlx::QueryBuilder::new(format!("INSERT INTO {} (", table.as_str()));
        let mut sep = qb.separated(", ");
        for col in columns {
            sep.push(*col);
        }
        sep.push_unseparated(") VALUES (");
        let mut vsep = qb.separated(", ");
        for v in values {
            match v {
                SqlValue::Text(s) => vsep.push_bind(s.as_str()),
                SqlValue::Integer(i) => vsep.push_bind(*i),
                SqlValue::Null => vsep.push_bind(None::<&str>),
                SqlValue::Real(f) => vsep.push_bind(*f),
            };
        }
        vsep.push_unseparated(")");
        let r = qb.build().execute(&mut self.conn).await?;
        Ok(r.rows_affected())
    }
    pub(super) async fn execute_generic_update(
        &mut self,
        table: TableName,
        set_columns: &[&str],
        set_values: &[SqlValue],
        filter_columns: &[&str],
        filter_values: &[SqlValue],
    ) -> Result<u64, WriteError> {
        if set_columns.is_empty() {
            return Err(WriteError::InvalidCommand(format!(
                "update {} requires at least one set column",
                table.as_str()
            )));
        }
        if set_columns.len() != set_values.len() {
            return Err(WriteError::InvalidCommand(format!(
                "update {} has {} set columns but {} set values",
                table.as_str(),
                set_columns.len(),
                set_values.len()
            )));
        }
        if filter_columns.is_empty() {
            return Err(WriteError::InvalidCommand(format!(
                "update {} requires at least one filter column",
                table.as_str()
            )));
        }
        if filter_columns.len() != filter_values.len() {
            return Err(WriteError::InvalidCommand(format!(
                "update {} has {} filter columns but {} filter values",
                table.as_str(),
                filter_columns.len(),
                filter_values.len()
            )));
        }

        let mut qb = sqlx::QueryBuilder::new(format!("UPDATE {} SET ", table.as_str()));
        for (i, (col, val)) in set_columns.iter().zip(set_values).enumerate() {
            if i > 0 {
                qb.push(", ");
            }
            qb.push(format_args!("{col} = "));
            Self::bind_value(&mut qb, val);
        }
        qb.push(" WHERE ");
        for (i, (col, val)) in filter_columns.iter().zip(filter_values).enumerate() {
            if i > 0 {
                qb.push(" AND ");
            }
            qb.push(format_args!("{col} = "));
            Self::bind_value(&mut qb, val);
        }
        let r = qb.build().execute(&mut self.conn).await?;
        Ok(r.rows_affected())
    }
    pub(super) async fn execute_generic_delete(
        &mut self,
        table: TableName,
        filter_columns: &[&str],
        filter_values: &[SqlValue],
    ) -> Result<u64, WriteError> {
        if filter_columns.is_empty() {
            return Err(WriteError::InvalidCommand(format!(
                "delete from {} requires at least one filter column",
                table.as_str()
            )));
        }
        if filter_columns.len() != filter_values.len() {
            return Err(WriteError::InvalidCommand(format!(
                "delete from {} has {} filter columns but {} filter values",
                table.as_str(),
                filter_columns.len(),
                filter_values.len()
            )));
        }

        let mut qb = sqlx::QueryBuilder::new(format!("DELETE FROM {} WHERE ", table.as_str()));
        for (i, (col, val)) in filter_columns.iter().zip(filter_values).enumerate() {
            if i > 0 {
                qb.push(" AND ");
            }
            qb.push(format_args!("{col} = "));
            Self::bind_value(&mut qb, val);
        }
        let r = qb.build().execute(&mut self.conn).await?;
        Ok(r.rows_affected())
    }
    pub(super) async fn execute_generic_upsert(
        &mut self,
        table: TableName,
        columns: &[&str],
        values: &[SqlValue],
        conflict_columns: &[&str],
        update_columns: &[&str],
    ) -> Result<u64, WriteError> {
        if columns.len() != values.len() {
            return Err(WriteError::InvalidCommand(format!(
                "upsert into {} has {} columns but {} values",
                table.as_str(),
                columns.len(),
                values.len()
            )));
        }
        if conflict_columns.is_empty() {
            return Err(WriteError::InvalidCommand(format!(
                "upsert into {} requires at least one conflict column",
                table.as_str()
            )));
        }
        if update_columns.is_empty() {
            return Err(WriteError::InvalidCommand(format!(
                "upsert into {} requires at least one update column",
                table.as_str()
            )));
        }

        let mut qb = sqlx::QueryBuilder::new(format!("INSERT INTO {} (", table.as_str()));
        let mut sep = qb.separated(", ");
        for col in columns {
            sep.push(*col);
        }
        sep.push_unseparated(") VALUES (");
        let mut vsep = qb.separated(", ");
        for v in values {
            match v {
                SqlValue::Text(s) => vsep.push_bind(s.as_str()),
                SqlValue::Integer(i) => vsep.push_bind(*i),
                SqlValue::Null => vsep.push_bind(None::<&str>),
                SqlValue::Real(f) => vsep.push_bind(*f),
            };
        }
        vsep.push_unseparated(") ON CONFLICT(");
        let mut csep = qb.separated(", ");
        for col in conflict_columns {
            csep.push(*col);
        }
        csep.push_unseparated(") DO UPDATE SET ");
        let mut usep = qb.separated(", ");
        for col in update_columns {
            usep.push(format_args!("{col} = excluded.{col}"));
        }
        let r = qb.build().execute(&mut self.conn).await?;
        Ok(r.rows_affected())
    }

    // ── Enrichment helpers ─────────────────────────────────────────────────
}
