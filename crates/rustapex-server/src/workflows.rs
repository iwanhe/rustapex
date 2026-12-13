//! Workflow engine wiring (E09-002, ADR-0024): the engine finds a workflow's subject row
//! through the application's datasource registry and catalogue, like form regions do.

use std::sync::Arc;

use async_trait::async_trait;
use rustapex_db::{DatabaseAdapter, DatabaseError};
use rustapex_metadata::ApplicationDefinition;
use rustapex_metadata::model::Workflow;
use rustapex_workflow::{SubjectAccess, SubjectResolver, WorkflowError};

use crate::datasources::{CatalogError, DatasourceRegistry};

/// Resolves subjects through the server's [`DatasourceRegistry`].
#[derive(Debug)]
pub(crate) struct RegistrySubjects(pub(crate) Arc<DatasourceRegistry>);

fn catalog_error(e: CatalogError) -> WorkflowError {
    match e {
        CatalogError::Database(e) => WorkflowError::Datasource(e),
        // A secret that is missing or not allowed: the datasource cannot be reached.
        CatalogError::Datasource(e) => {
            WorkflowError::Datasource(DatabaseError::Unavailable(e.to_string()))
        }
    }
}

#[async_trait]
impl SubjectResolver for RegistrySubjects {
    async fn subject(
        &self,
        definition: &ApplicationDefinition,
        workflow: &Workflow,
    ) -> Result<(Arc<dyn DatabaseAdapter>, SubjectAccess), WorkflowError> {
        let subject = &workflow.subject;
        let ds = definition
            .datasources
            .get(&subject.datasource)
            .ok_or_else(|| {
                WorkflowError::Corrupt(format!("unknown datasource `{}`", subject.datasource))
            })?;
        let meta = self
            .0
            .describe(ds, subject.schema.as_deref(), &subject.table)
            .await
            .map_err(catalog_error)?;
        let adapter = self
            .0
            .adapter(ds)
            .map_err(|e| catalog_error(CatalogError::Datasource(e)))?;
        let access = SubjectAccess::new(adapter.dialect(), subject, &meta)?;
        Ok((adapter, access))
    }
}
