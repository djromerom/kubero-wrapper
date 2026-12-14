// Offline tests use the Kubernetes 1.37.2 admission CEL compiler and JSON patcher.
// They do not start an API server, read kubeconfig or contact a cluster.
package native_test

import (
	"context"
	"encoding/json"
	"io"
	"os"
	"reflect"
	"strings"
	"testing"

	celgo "github.com/google/cel-go/cel"
	"github.com/google/cel-go/common/types"
	admissionv1 "k8s.io/api/admission/v1"
	ar "k8s.io/api/admissionregistration/v1"
	metav1 "k8s.io/apimachinery/pkg/apis/meta/v1"
	"k8s.io/apimachinery/pkg/apis/meta/v1/unstructured"
	"k8s.io/apimachinery/pkg/runtime"
	"k8s.io/apimachinery/pkg/runtime/schema"
	"k8s.io/apimachinery/pkg/util/version"
	yamlutil "k8s.io/apimachinery/pkg/util/yaml"
	"k8s.io/apiserver/pkg/admission"
	ac "k8s.io/apiserver/pkg/admission/plugin/cel"
	"k8s.io/apiserver/pkg/admission/plugin/policy/mutating/patch"
	celconfig "k8s.io/apiserver/pkg/apis/cel"
	"k8s.io/apiserver/pkg/authentication/user"
	"k8s.io/apiserver/pkg/cel/environment"
)

const ns = "woodpecker-students-canary"
const creator = "system:serviceaccount:woodpecker:atlas-canary-agent"

type expr struct {
	text, name string
	typ        *celgo.Type
}

func (e expr) GetExpression() string      { return e.text }
func (e expr) GetName() string            { return e.name }
func (e expr) ReturnTypes() []*celgo.Type { return []*celgo.Type{e.typ} }

func docs(t *testing.T, path string) []*unstructured.Unstructured {
	t.Helper()
	f, err := os.Open(path)
	if err != nil {
		t.Fatal(err)
	}
	defer f.Close()
	dec := yamlutil.NewYAMLOrJSONDecoder(f, 4096)
	var out []*unstructured.Unstructured
	for {
		var obj map[string]interface{}
		err = dec.Decode(&obj)
		if err == io.EOF {
			break
		}
		if err != nil {
			t.Fatal(err)
		}
		if obj != nil {
			// Use Kubernetes JSON number normalization on both input and expected objects.
			data, err := json.Marshal(obj)
			if err != nil {
				t.Fatal(err)
			}
			var normalized unstructured.Unstructured
			if err := json.Unmarshal(data, &normalized); err != nil {
				t.Fatal(err)
			}
			out = append(out, &normalized)
		}
	}
	return out
}
func decode(t *testing.T, path string, target interface{}) {
	t.Helper()
	b, err := json.Marshal(docs(t, path)[0])
	if err != nil {
		t.Fatal(err)
	}
	if err = json.Unmarshal(b, target); err != nil {
		t.Fatal(err)
	}
}
func compiler(t *testing.T, variables []ar.Variable, patches bool) *ac.CompositedCompiler {
	t.Helper()
	c, err := ac.NewCompositedCompiler(environment.MustBaseEnvSet(version.MajorMinor(1, 37)))
	if err != nil {
		t.Fatal(err)
	}
	for _, v := range variables {
		// Kubernetes policy variables permit any result type, including typed lists.
		r := c.CompileAndStoreVariable(expr{v.Expression, v.Name, celgo.AnyType}, ac.OptionalVariableDeclarations{HasPatchTypes: patches}, environment.NewExpressions)
		if r.Error != nil {
			t.Fatal(r.Error)
		}
	}
	return c
}
func attrs(obj *unstructured.Unstructured, operation admission.Operation, who string) (*admission.VersionedAttributes, *admissionv1.AdmissionRequest, schema.GroupVersionResource) {
	resource := "pods"
	if obj.GetKind() == "PersistentVolumeClaim" {
		resource = "persistentvolumeclaims"
	}
	gvr := schema.GroupVersionResource{Version: "v1", Resource: resource}
	gvk := obj.GroupVersionKind()
	old := runtime.Object(nil)
	if operation == admission.Update {
		old = obj.DeepCopy()
	}
	a := admission.NewAttributesRecord(obj, old, gvk, obj.GetNamespace(), obj.GetName(), gvr, "", operation, &metav1.CreateOptions{}, true, &user.DefaultInfo{Name: who})
	va := &admission.VersionedAttributes{Attributes: a, VersionedKind: gvk, VersionedObject: admission.NewLazyObject(obj), VersionedOldObject: admission.NewLazyObject(old)}
	return va, ac.CreateAdmissionRequest(a, metav1.GroupVersionResource{Version: "v1", Resource: resource}, metav1.GroupVersionKind{Version: "v1", Kind: obj.GetKind()}), gvr
}
func conditions(t *testing.T, c *ac.CompositedCompiler, expressions []string, obj *unstructured.Unstructured, op admission.Operation, who string) []bool {
	t.Helper()
	list := []ac.ExpressionAccessor{}
	for _, s := range expressions {
		list = append(list, expr{s, "", celgo.BoolType})
	}
	evaluator := c.CompileCondition(list, ac.OptionalVariableDeclarations{}, environment.NewExpressions)
	if errs := evaluator.CompilationErrors(); len(errs) > 0 {
		t.Fatal(errs)
	}
	va, request, _ := attrs(obj, op, who)
	results, _, err := evaluator.ForInput(context.Background(), va, request, ac.OptionalVariableBindings{}, nil, celconfig.RuntimeCELCostBudget)
	if err != nil {
		t.Fatal(err)
	}
	out := []bool{}
	for _, r := range results {
		if r.Error != nil {
			t.Fatal(r.Error)
		}
		out = append(out, r.EvalResult == types.True)
	}
	return out
}
func mutate(t *testing.T, obj *unstructured.Unstructured) *unstructured.Unstructured {
	t.Helper()
	var p ar.MutatingAdmissionPolicy
	decode(t, "../../10-identity.map.yaml", &p)
	c := compiler(t, p.Spec.Variables, true)
	if !conditions(t, c, []string{p.Spec.MatchConditions[0].Expression}, obj, admission.Create, creator)[0] {
		return obj.DeepCopy()
	}
	result := obj.DeepCopy()
	for _, m := range p.Spec.Mutations {
		evaluator := c.CompileMutatingEvaluator(&patch.JSONPatchCondition{Expression: m.JSONPatch.Expression}, ac.OptionalVariableDeclarations{HasPatchTypes: true}, environment.NewExpressions)
		if errs := evaluator.CompilationErrors(); len(errs) > 0 {
			t.Fatal(errs)
		}
		va, _, gvr := attrs(result, admission.Create, creator)
		// The real MAP dispatcher supplies this context for lazy policy variables.
		r, err := patch.NewJSONPatcher(evaluator).Patch(c.CreateContext(context.Background()), patch.Request{MatchedResource: gvr, VersionedAttributes: va, ObjectInterfaces: admission.NewObjectInterfacesFromScheme(runtime.NewScheme())}, celconfig.RuntimeCELCostBudget)
		if err != nil {
			t.Fatal(err)
		}
		result = r.(*unstructured.Unstructured)
	}
	return result
}
func rejects(t *testing.T, file string, obj *unstructured.Unstructured, op admission.Operation, who string) []string {
	t.Helper()
	var p ar.ValidatingAdmissionPolicy
	decode(t, file, &p)
	c := compiler(t, p.Spec.Variables, false)
	if !conditions(t, c, []string{p.Spec.MatchConditions[0].Expression}, obj, op, who)[0] {
		return nil
	}
	list := []string{}
	for _, v := range p.Spec.Validations {
		list = append(list, v.Expression)
	}
	values := conditions(t, c, list, obj, op, who)
	out := []string{}
	for i, ok := range values {
		if !ok {
			out = append(out, p.Spec.Validations[i].Message)
		}
	}
	return out
}
func TestGuardFixtures(t *testing.T) {
	for _, obj := range docs(t, "../pods.yaml") {
		t.Run(obj.GetName(), func(t *testing.T) {
			got := rejects(t, "../../20-guard.vap.yaml", obj, admission.Create, creator)
			allow := obj.GetName() == "safe" || obj.GetNamespace() != ns
			if (len(got) == 0) != allow {
				t.Fatalf("allow=%v rejections=%v", allow, got)
			}
		})
	}
}
func TestMutationPhysicalRemoval(t *testing.T) {
	input := docs(t, "../mutation/input.yaml")
	expected := docs(t, "../mutation/expected.yaml")
	for i, obj := range input {
		t.Run(obj.GetName(), func(t *testing.T) {
			got := mutate(t, obj)
			want := obj
			if obj.GetNamespace() == ns {
				want = expected[i]
			}
			if !reflect.DeepEqual(got.Object, want.Object) {
				a, _ := json.Marshal(got)
				t.Fatalf("unexpected physical result: %s", a)
			}
			again := mutate(t, got)
			if !reflect.DeepEqual(got.Object, again.Object) {
				t.Fatal("not idempotent")
			}
		})
	}
	t.Run("arbitrary-token-name-and-multiple-containers", func(t *testing.T) {
		b, _ := json.Marshal(input[0])
		b = []byte(strings.ReplaceAll(string(b), "kube-api-access-test", "student-renamed-token"))
		var obj unstructured.Unstructured
		if err := json.Unmarshal(b, &obj); err != nil {
			t.Fatal(err)
		}
		// Missing volumeMounts in index 0 must not shift the patch for index 1.
		containers, _, _ := unstructured.NestedSlice(obj.Object, "spec", "containers")
		noMounts := runtime.DeepCopyJSONValue(containers[0]).(map[string]interface{})
		delete(noMounts, "volumeMounts")
		noMounts["name"] = "no-mounts"
		unstructured.SetNestedSlice(obj.Object, append([]interface{}{noMounts}, containers...), "spec", "containers")
		got := mutate(t, &obj)
		serialized, _ := json.Marshal(got)
		if strings.Contains(string(serialized), "student-renamed-token") || strings.Contains(string(serialized), "serviceAccountToken") {
			t.Fatal("token reference remains")
		}
		vols, _, _ := unstructured.NestedSlice(got.Object, "spec", "volumes")
		if len(vols) != 1 {
			t.Fatal("workspace was lost")
		}
		if reflect.DeepEqual(got.Object, obj.Object) {
			t.Fatal("patch not applied")
		}
	})
	t.Run("absent-optional-fields", func(t *testing.T) {
		obj := docs(t, "../pods.yaml")[0]
		delete(obj.Object["spec"].(map[string]interface{}), "volumes")
		cs, _, _ := unstructured.NestedSlice(obj.Object, "spec", "containers")
		delete(cs[0].(map[string]interface{}), "volumeMounts")
		unstructured.SetNestedSlice(obj.Object, cs, "spec", "containers")
		mutate(t, obj)
	})
}
func TestFinalValidationAndReinjection(t *testing.T) {
	obj := docs(t, "../mutation/input.yaml")[0]
	delete(obj.Object["spec"].(map[string]interface{}), "ephemeralContainers")
	clean := mutate(t, obj)
	if got := rejects(t, "../../20-guard.vap.yaml", clean, admission.Create, creator); len(got) > 0 {
		t.Fatal(got)
	}
	vols, _, _ := unstructured.NestedSlice(obj.Object, "spec", "volumes")
	unstructured.SetNestedSlice(clean.Object, vols, "spec", "volumes")
	if got := rejects(t, "../../20-guard.vap.yaml", clean, admission.Create, creator); len(got) == 0 {
		t.Fatal("later injection accepted")
	}
	if got := rejects(t, "../../20-guard.vap.yaml", mutate(t, clean), admission.Create, creator); len(got) > 0 {
		t.Fatal(got)
	}
}
func TestRequesterAndUpdate(t *testing.T) {
	obj := docs(t, "../pods.yaml")[0]
	for _, who := range []string{"system:serviceaccount:" + ns + ":atlas-ci-runner", "system:serviceaccount:woodpecker:default", "student"} {
		t.Run(who, func(t *testing.T) {
			if len(rejects(t, "../../20-guard.vap.yaml", obj, admission.Create, who)) == 0 {
				t.Fatal("unauthorized creator accepted")
			}
		})
	}
	unstructured.SetNestedField(obj.Object, true, "spec", "automountServiceAccountToken")
	if len(rejects(t, "../../20-guard.vap.yaml", obj, admission.Update, creator)) == 0 {
		t.Fatal("unsafe update accepted")
	}
}
func TestPVCFixtures(t *testing.T) {
	for _, obj := range docs(t, "../storage/claims.yaml") {
		t.Run(obj.GetName(), func(t *testing.T) {
			got := rejects(t, "../../30-storage.vap.yaml", obj, admission.Create, creator)
			if (len(got) == 0) != (obj.GetName() == "safe-pvc") {
				t.Fatal(got)
			}
		})
	}
	obj := docs(t, "../storage/claims.yaml")[0]
	if len(rejects(t, "../../30-storage.vap.yaml", obj, admission.Create, "student")) == 0 {
		t.Fatal("foreign PVC creator accepted")
	}
	unstructured.SetNestedField(obj.Object, "pvc-bound-by-controller", "spec", "volumeName")
	if got := rejects(t, "../../30-storage.vap.yaml", obj, admission.Update, "system:controller:persistent-volume-binder"); len(got) > 0 {
		t.Fatal("legitimate binding rejected", got)
	}
}

func TestGuardBoundaries(t *testing.T) {
	cases := []struct {
		name string
		edit func(*unstructured.Unstructured)
	}{
		{"inherited-pull-secret", func(o *unstructured.Unstructured) {
			unstructured.SetNestedSlice(o.Object, []interface{}{map[string]interface{}{"name": "inherited-secret"}}, "spec", "imagePullSecrets")
		}},
		{"unprivileged-debug-still-denied", func(o *unstructured.Unstructured) {
			cs, _, _ := unstructured.NestedSlice(o.Object, "spec", "containers")
			cs[0].(map[string]interface{})["name"] = "debug"
			unstructured.SetNestedSlice(o.Object, cs, "spec", "ephemeralContainers")
		}},
		{"container-overrides-nonroot-pod", func(o *unstructured.Unstructured) {
			cs, _, _ := unstructured.NestedSlice(o.Object, "spec", "containers")
			cs[0].(map[string]interface{})["securityContext"].(map[string]interface{})["runAsUser"] = int64(0)
			unstructured.SetNestedSlice(o.Object, cs, "spec", "containers")
		}},
		{"init-secret-env", func(o *unstructured.Unstructured) {
			cs, _, _ := unstructured.NestedSlice(o.Object, "spec", "containers")
			cs[0].(map[string]interface{})["name"] = "init"
			cs[0].(map[string]interface{})["envFrom"] = []interface{}{map[string]interface{}{"secretRef": map[string]interface{}{"name": "nas"}}}
			unstructured.SetNestedSlice(o.Object, cs, "spec", "initContainers")
		}},
		{"dangling-mount", func(o *unstructured.Unstructured) { delete(o.Object["spec"].(map[string]interface{}), "volumes") }},
	}
	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			o := docs(t, "../pods.yaml")[0]
			tc.edit(o)
			if len(rejects(t, "../../20-guard.vap.yaml", o, admission.Create, creator)) == 0 {
				t.Fatal("unsafe boundary accepted")
			}
		})
	}
}
