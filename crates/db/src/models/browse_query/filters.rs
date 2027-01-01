//! Compiles a validated [`FilterNode`] tree into branch-specific SQL, shared by
//! every listing and its count so a page cannot drift from its total.

use super::model::{
    Conjunction, FilterField, FilterNode, FilterOperator, FilterValue, expect_bool, expect_number,
    expect_text, expect_text_list, validate_clause,
};
use super::repo::{Branch, BrowseParams};
use crate::models::error::ModelError;
use sqlx::{QueryBuilder, Sqlite};

pub(super) fn push_item_filter(
    b: &mut QueryBuilder<Sqlite>,
    filter: Option<&FilterNode>,
    params: &BrowseParams<'_>,
) -> Result<(), ModelError> {
    if let Some(node) = filter {
        b.push(" AND ");
        push_predicate(b, node, Branch::Item, params)?;
    }
    Ok(())
}

pub(super) fn push_show_filter(
    b: &mut QueryBuilder<Sqlite>,
    filter: Option<&FilterNode>,
    params: &BrowseParams<'_>,
) -> Result<(), ModelError> {
    if let Some(node) = filter {
        b.push(" AND ");
        push_predicate(b, node, Branch::Show, params)?;
    }
    Ok(())
}

/// Push one predicate expression (no leading `AND`) for a branch.
fn push_predicate(
    b: &mut QueryBuilder<Sqlite>,
    node: &FilterNode,
    branch: Branch,
    params: &BrowseParams<'_>,
) -> Result<(), ModelError> {
    match node {
        FilterNode::Clause {
            field,
            operator,
            value,
        } => push_clause(b, *field, *operator, value, branch, params),
        FilterNode::Group {
            conjunction,
            children,
        } => {
            if children.is_empty() {
                return Err(ModelError::InvalidModel(
                    "filter group requires at least one child",
                ));
            }
            b.push("(");
            for (i, child) in children.iter().enumerate() {
                if i > 0 {
                    b.push(match conjunction {
                        Conjunction::And => " AND ",
                        Conjunction::Or => " OR ",
                    });
                }
                push_predicate(b, child, branch, params)?;
            }
            b.push(")");
            Ok(())
        }
    }
}

fn push_clause(
    b: &mut QueryBuilder<Sqlite>,
    field: FilterField,
    operator: FilterOperator,
    value: &FilterValue,
    branch: Branch,
    params: &BrowseParams<'_>,
) -> Result<(), ModelError> {
    validate_clause(field, operator, value)?;
    match field {
        FilterField::Title => {
            let expr = match branch {
                Branch::Item => "COALESCE(ov_title.override_value, mm.title)",
                Branch::Show => "ts.title",
            };
            push_scalar(b, expr, operator, value)
        }
        FilterField::Kind => push_scalar(b, "l.type", operator, value),
        FilterField::Year => {
            let expr = match branch {
                Branch::Item => "COALESCE(CAST(ov_year.override_value AS INTEGER), mm.year)",
                Branch::Show => "ts.year",
            };
            push_scalar(b, expr, operator, value)
        }
        FilterField::Rating => {
            let expr = match branch {
                Branch::Item => "mm.vote_average",
                Branch::Show => "ts.score",
            };
            push_scalar(b, expr, operator, value)
        }
        FilterField::Runtime => {
            let expr = match branch {
                Branch::Item => "COALESCE(CAST(ov_runtime.override_value AS INTEGER), mm.runtime)",
                Branch::Show => "ts.average_runtime",
            };
            push_scalar(b, expr, operator, value)
        }
        FilterField::Added => {
            let expr = match branch {
                Branch::Item => "mi.created_at",
                Branch::Show => "ts.created_at",
            };
            push_scalar(b, expr, operator, value)
        }
        FilterField::AddedWithinDays => {
            let days = expect_number(value)?;
            let expr = match branch {
                Branch::Item => "mi.created_at",
                Branch::Show => "ts.created_at",
            };
            b.push(expr);
            b.push(" >= ");
            b.push_bind(params.now - days * 86_400);
            Ok(())
        }
        FilterField::Unmatched => {
            let expr = match branch {
                Branch::Item => crate::models::media_item::UNMATCHED_ITEM,
                Branch::Show => crate::models::media_item::UNMATCHED_SHOW,
            };
            push_scalar(b, expr, operator, value)
        }
        FilterField::Watched => {
            let watched = expect_bool(value)?;
            let Some(viewer) = params.viewer else {
                // No account (guest) has no playback state: `watched` is false
                // for everything, so `watched = true` matches nothing.
                b.push(if watched { "0" } else { "1" });
                return Ok(());
            };
            if !watched {
                b.push("NOT ");
            }
            match branch {
                Branch::Item => {
                    b.push(
                        "EXISTS (SELECT 1 FROM playback_progress ps \
                          WHERE ps.media_item_id = mi.id AND ps.user_id = ",
                    );
                    b.push_bind(viewer.clone());
                    b.push(" AND ps.completed = 1)");
                }
                Branch::Show => {
                    b.push(
                        "EXISTS (SELECT 1 FROM tv_seasons tvs \
                          JOIN media_items emi ON emi.season_id = tvs.id \
                          JOIN playback_progress ps ON ps.media_item_id = emi.id \
                          WHERE tvs.show_id = ts.id AND ps.user_id = ",
                    );
                    b.push_bind(viewer.clone());
                    b.push(" AND ps.completed = 1)");
                }
            }
            Ok(())
        }
        FilterField::Company => {
            let text = expect_text(value)?;
            b.push("EXISTS (SELECT 1 FROM ");
            match branch {
                Branch::Item => {
                    b.push(
                        "media_item_companies mic \
                          JOIN companies c ON c.id = mic.company_id \
                          WHERE mic.media_item_id = mi.id AND UPPER(c.name) LIKE '%' || UPPER(",
                    );
                }
                Branch::Show => {
                    b.push(
                        "tv_seasons tvs \
                          JOIN media_items emi ON emi.season_id = tvs.id \
                          JOIN media_item_companies mic ON mic.media_item_id = emi.id \
                          JOIN companies c ON c.id = mic.company_id \
                          WHERE tvs.show_id = ts.id AND UPPER(c.name) LIKE '%' || UPPER(",
                    );
                }
            }
            b.push_bind(text.to_owned());
            b.push(") || '%')");
            Ok(())
        }
        FilterField::Network => {
            let text = expect_text(value)?;
            match branch {
                // A movie has no network — the show branch is the only match.
                Branch::Item => {
                    b.push("0");
                }
                Branch::Show => {
                    b.push("UPPER(ts.original_network) LIKE '%' || UPPER(");
                    b.push_bind(text.to_owned());
                    b.push(") || '%'");
                }
            }
            Ok(())
        }
        FilterField::OriginalLanguage | FilterField::Country => {
            let expr = match (field, branch) {
                (FilterField::OriginalLanguage, Branch::Item) => "mm.original_language",
                (FilterField::OriginalLanguage, Branch::Show) => "ts.original_language",
                (_, Branch::Item) => "mm.original_country",
                (_, Branch::Show) => "ts.original_country",
            };
            push_origin(b, expr, field, operator, value)
        }
        FilterField::ReleaseDate => {
            let expr = match branch {
                Branch::Item => "mm.air_date",
                Branch::Show => "ts.first_aired",
            };
            push_scalar(b, expr, operator, value)
        }
        FilterField::ContentRating => {
            let expr = match branch {
                Branch::Item => "mm.content_rating",
                Branch::Show => "ts.content_rating",
            };
            push_scalar(b, expr, operator, value)
        }
        FilterField::Library => {
            let expr = match branch {
                Branch::Item => "mi.library_id",
                Branch::Show => "ts.library_id",
            };
            push_scalar(b, expr, operator, value)
        }
        FilterField::MarinerScore => {
            let expr = match branch {
                Branch::Item => "mm.mariner_score",
                Branch::Show => "ts.mariner_score",
            };
            push_scalar(b, expr, operator, value)
        }
        FilterField::ProviderScore => {
            let FilterValue::ProviderScore {
                provider,
                metric,
                threshold,
            } = value
            else {
                return Err(ModelError::InvalidModel(
                    "provider_score expects a provider-score value",
                ));
            };
            let entity_type = match branch {
                Branch::Item => "movie",
                Branch::Show => "show",
            };
            let id_expr = match branch {
                Branch::Item => "mi.id",
                Branch::Show => "ts.id",
            };
            let comparison = match operator {
                FilterOperator::Gt => " > ",
                FilterOperator::Gte => " >= ",
                FilterOperator::Lt => " < ",
                FilterOperator::Lte => " <= ",
                _ => {
                    return Err(ModelError::InvalidModel(
                        "provider_score accepts only comparison operators",
                    ));
                }
            };
            b.push("EXISTS (SELECT 1 FROM provider_scores ps WHERE ps.entity_type = ");
            b.push_bind(entity_type);
            b.push(" AND ps.entity_id = ");
            b.push(id_expr);
            b.push(" AND ps.provider = ");
            b.push_bind(provider.to_ascii_lowercase());
            b.push(" AND ps.metric = ");
            b.push_bind(metric.as_str());
            b.push(" AND ps.normalized");
            b.push(comparison);
            b.push_bind(*threshold);
            b.push(")");
            Ok(())
        }
        FilterField::Genre => {
            let ids = expect_text_list(operator, value)?;
            let (prefix, suffix) = match operator {
                FilterOperator::In => ("EXISTS (", ")"),
                FilterOperator::NotIn => ("NOT EXISTS (", ")"),
                _ => {
                    return Err(ModelError::InvalidModel(
                        "genre accepts only 'in' or 'not_in'",
                    ));
                }
            };
            b.push(prefix);
            match branch {
                Branch::Item => {
                    b.push("SELECT 1 FROM media_item_genres mig WHERE mig.media_item_id = mi.id AND mig.genre_id IN (");
                }
                Branch::Show => {
                    b.push(
                        "SELECT 1 FROM tv_seasons tvs \
                          JOIN media_items emi ON emi.season_id = tvs.id \
                          JOIN media_item_genres mig ON mig.media_item_id = emi.id \
                          WHERE tvs.show_id = ts.id AND mig.genre_id IN (",
                    );
                }
            }
            push_text_list(b, ids);
            b.push(")");
            b.push(suffix);
            Ok(())
        }
        FilterField::Person => {
            let ids = expect_text_list(operator, value)?;
            let (prefix, suffix) = match operator {
                FilterOperator::In => ("EXISTS (", ")"),
                FilterOperator::NotIn => ("NOT EXISTS (", ")"),
                _ => {
                    return Err(ModelError::InvalidModel(
                        "person accepts only 'in' or 'not_in'",
                    ));
                }
            };
            b.push(prefix);
            match branch {
                Branch::Item => {
                    b.push(
                        "SELECT 1 FROM media_item_cast mic \
                          WHERE mic.media_item_id = mi.id AND mic.person_id IN (",
                    );
                    push_text_list(b, ids);
                    b.push(
                        ") UNION SELECT 1 FROM media_item_crew micr \
                          WHERE micr.media_item_id = mi.id AND micr.person_id IN (",
                    );
                    push_text_list(b, ids);
                    b.push(")");
                }
                Branch::Show => {
                    b.push(
                        "SELECT 1 FROM tv_seasons tvs \
                          JOIN media_items emi ON emi.season_id = tvs.id \
                          LEFT JOIN media_item_cast mic ON mic.media_item_id = emi.id \
                          LEFT JOIN media_item_crew micr ON micr.media_item_id = emi.id \
                          WHERE tvs.show_id = ts.id AND (mic.person_id IN (",
                    );
                    push_text_list(b, ids);
                    b.push(") OR micr.person_id IN (");
                    push_text_list(b, ids);
                    b.push("))");
                }
            }
            b.push(suffix);
            Ok(())
        }
    }
}

/// A scalar comparison: nullable columns never match a comparison against
/// NULL, `not_in`/`not_eq` included (SQL three-valued logic); callers who want
/// unrated content to survive a negative filter need an explicit OR group.
/// Older provider rows can hold a language tag or a bibliographic alias.
fn push_origin(
    b: &mut QueryBuilder<Sqlite>,
    expr: &str,
    field: FilterField,
    operator: FilterOperator,
    value: &FilterValue,
) -> Result<(), ModelError> {
    let values = match value {
        FilterValue::Text(text) => std::slice::from_ref(text),
        FilterValue::TextList(list) => list.as_slice(),
        _ => return Err(ModelError::InvalidModel("expected origin codes")),
    };
    let mut codes = std::collections::BTreeSet::new();
    for text in values {
        if field == FilterField::OriginalLanguage
            && let Some(language) = mariner_types::normalize_language(text)
        {
            codes.extend(mariner_types::language_aliases(&language).map(str::to_owned));
        } else {
            codes.insert(text.trim().to_ascii_lowercase());
        }
    }
    if field == FilterField::OriginalLanguage {
        b.push("lower(substr(trim(")
            .push(expr)
            .push("),1,instr(replace(trim(")
            .push(expr)
            .push("),'_','-')||'-','-')-1))");
    } else {
        b.push("lower(trim(").push(expr).push("))");
    }
    b.push(if operator == FilterOperator::NotIn {
        " NOT IN ("
    } else {
        " IN ("
    });
    push_text_list(b, &codes.into_iter().collect::<Vec<_>>());
    b.push(")");
    Ok(())
}

fn push_scalar(
    b: &mut QueryBuilder<Sqlite>,
    expr: &str,
    operator: FilterOperator,
    value: &FilterValue,
) -> Result<(), ModelError> {
    match operator {
        FilterOperator::In | FilterOperator::NotIn => {
            let values = expect_text_list(operator, value)?;
            b.push(expr);
            b.push(if operator == FilterOperator::In {
                " IN ("
            } else {
                " NOT IN ("
            });
            push_text_list(b, values);
            b.push(")");
        }
        FilterOperator::Contains => {
            let text = expect_text(value)?;
            b.push("UPPER(");
            b.push(expr);
            b.push(") LIKE '%' || UPPER(");
            b.push_bind(text.to_owned());
            b.push(") || '%'");
        }
        FilterOperator::Eq
        | FilterOperator::NotEq
        | FilterOperator::Gt
        | FilterOperator::Gte
        | FilterOperator::Lt
        | FilterOperator::Lte => {
            b.push(expr);
            b.push(match operator {
                FilterOperator::Eq => " = ",
                FilterOperator::NotEq => " <> ",
                FilterOperator::Gt => " > ",
                FilterOperator::Gte => " >= ",
                FilterOperator::Lt => " < ",
                FilterOperator::Lte => " <= ",
                FilterOperator::In | FilterOperator::NotIn | FilterOperator::Contains => {
                    return Err(ModelError::InvalidModel(
                        "this filter accepts only comparison operators",
                    ));
                }
            });
            push_scalar_bind(b, value)?;
        }
    }
    Ok(())
}

fn push_scalar_bind(b: &mut QueryBuilder<Sqlite>, value: &FilterValue) -> Result<(), ModelError> {
    match value {
        FilterValue::Text(v) => {
            b.push_bind(v.clone());
        }
        FilterValue::Number(v) => {
            b.push_bind(*v);
        }
        FilterValue::Float(v) => {
            b.push_bind(*v);
        }
        FilterValue::Bool(v) => {
            b.push_bind(*v);
        }
        FilterValue::TextList(_) => {
            return Err(ModelError::InvalidModel(
                "a list value needs 'in' or 'not_in'",
            ));
        }
        FilterValue::ProviderScore { .. } => {
            return Err(ModelError::InvalidModel(
                "a provider-score value needs the provider_score field",
            ));
        }
    }
    Ok(())
}

fn push_text_list(b: &mut QueryBuilder<Sqlite>, values: &[String]) {
    if values.is_empty() {
        b.push("SELECT 1 WHERE 0");
        return;
    }
    let mut separated = b.separated(", ");
    for value in values {
        separated.push_bind(value.clone());
    }
}
