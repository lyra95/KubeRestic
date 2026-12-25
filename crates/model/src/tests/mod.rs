mod admission;
mod deployment;
mod volumes;

use crate::cluster::Cluster;
use serde_json::json;

fn stateful() -> Cluster {
    let mut c = Cluster::new();
    c.plan["spec"]["source"] = json!({"persistentVolumeClaim":{"claimName":"data-wordpress-0"}});
    c.plan["spec"]["strategy"]["quiesce"]["scaleDown"]["kind"] = json!("StatefulSet");
    c.app["kind"] = json!("StatefulSet");
    c.app["spec"]["serviceName"] = json!("wordpress");
    c.app["spec"]["template"]["spec"]["volumes"] = json!([]);
    c.app["spec"]["volumeClaimTemplates"] = json!([{"metadata":{"name":"data"}}]);
    c.app["status"]["replicas"] = json!(1);
    c
}
