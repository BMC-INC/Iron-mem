//! Opt-in offline audit for a private development database. No content output.
//! The operator supplies a dedicated directory with test.db and queries.
use crate::{
    db, retrieval,
    sqlx::{self, Row},
    vectorstore,
};
#[tokio::test]
#[ignore = "requires a private, authorized SQLite fixture"]
async fn snapshot_probe() -> anyhow::Result<()> {
    let root = std::env::var("IRONMEM_AUDIT_DIR")?;
    let db = db::Database::new(&format!("sqlite://{root}/test.db?mode=ro")).await?;
    let queries = std::fs::read_to_string(format!("{root}/queries"))?;
    let mut report = String::new();
    let mut delivered = String::new();
    for q in queries.lines().filter(|s| !s.trim().is_empty()) {
        let t = std::time::Instant::now();
        let hits = retrieval::hybrid_search_in_namespace(
            &db,
            None,
            &vectorstore::BruteForceStore,
            "local",
            None,
            q,
            5,
        )
        .await?;
        let elapsed = t.elapsed().as_millis();
        let ids = hits.iter().map(|m| m.id).collect::<Vec<_>>();
        let gate = crate::egress::gate_memories_with_query(
            &db,
            hits,
            "local",
            "*",
            None,
            crate::egress::PurposeChannel::LocalOperator("ironmem:cli".into()),
            crate::egress::ConsumerCapabilities {
                reasoning_only_channel: true,
                exact_source_expansion: false,
                denial_diagnostics: false,
            },
            &crate::config::InfluenceConfig::default(),
            Some(q),
        )
        .await?;
        let permitted = crate::access::gate_ids(&gate);
        delivered += &format!("{q} {} {permitted:?}\n", t.elapsed().as_millis());
        report += &format!("{q} {elapsed} {ids:?}\n");
    }
    let mut matched = 0;
    let rows = sqlx::query("SELECT session_id FROM memories ORDER BY rowid DESC LIMIT 27")
        .fetch_all(&db.pool)
        .await?;
    for r in rows {
        let obs = db::get_observations_for_session(&db, &r.get::<String, _>("session_id")).await?;
        if obs
            .iter()
            .any(|o| !crate::reliability::observed(o).is_empty())
        {
            matched += 1
        }
    }
    println!("Sessions with bounded engineering signals in latest 27 rows = {matched}");
    use std::io::Write;
    std::fs::File::create_new(format!("{root}/ranking.txt"))?.write_all(report.as_bytes())?;
    std::fs::File::create_new(format!("{root}/delivered.txt"))?.write_all(delivered.as_bytes())?;
    Ok(())
}
