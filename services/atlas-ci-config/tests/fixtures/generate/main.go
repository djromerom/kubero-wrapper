// Test oracle only; the service is entirely Rust. No real keys or external endpoints.
package main

import (
	"bytes"
	"crypto/ed25519"
	"crypto/sha256"
	"crypto/x509"
	"encoding/base64"
	"encoding/json"
	"encoding/pem"
	"fmt"
	"github.com/yaronf/httpsign"
	"io"
	"net/http"
	"net/http/httptest"
	"os"
	"time"
)

func main() {
	// Fixed public test seed: never use as a credential.
	key := ed25519.NewKeyFromSeed(bytes.Repeat([]byte{42}, 32))
	raw, err := os.ReadFile("../request.json")
	must(err)
	var payload map[string]interface{}
	must(json.Unmarshal(raw, &payload))
	// Exactly the signer/client profile selected by Woodpecker v3.18.0 utils/http.go.
	signer, err := httpsign.NewEd25519Signer(key, httpsign.NewSignConfig(), httpsign.Headers("@request-target", "content-digest"))
	must(err)
	config := httpsign.NewClientConfig().SetSignatureName("woodpecker-ci-extensions").SetSigner(signer)
	client := httpsign.NewClient(http.Client{Timeout: 5 * time.Second}, config)
	captured := make(chan map[string]interface{}, 1)
	server := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		body, err := io.ReadAll(r.Body)
		must(err)
		captured <- map[string]interface{}{
			"method": r.Method, "target": r.RequestURI, "body": string(body),
			"signature_input": r.Header.Get("Signature-Input"), "signature": r.Header.Get("Signature"),
			"content_digest": r.Header.Get("Content-Digest"), "content_type": r.Header.Get("Content-Type"),
		}
		w.Header().Set("Content-Type", "application/json")
		_, err = io.WriteString(w, `{"configs":[]}`)
		must(err)
	}))
	defer server.Close()
	var requests []map[string]interface{}
	for _, c := range []struct{ name, method, target string }{
		{"public", "POST", "/ciconfig"},
		{"unicode-configuration", "POST", "/ciconfig"},
		{"query", "POST", "/ciconfig?tenant=atlas"},
		{"method", "GET", "/ciconfig"},
	} {
		if c.name == "unicode-configuration" {
			payload["configuration"] = []interface{}{map[string]interface{}{"name": ".woodpecker.yml", "data": "# prueba: <>& café 世界\nsteps: []\n"}}
		}
		var body bytes.Buffer
		// Same JSON encoder as Woodpecker: trailing LF and HTML escaping included.
		must(json.NewEncoder(&body).Encode(payload))
		req, err := http.NewRequest(c.method, server.URL+c.target, &body)
		must(err)
		req.Header.Set("Content-Type", "application/json")
		// No manual digest/signature: exercise Client.Do and actual HTTP transport.
		res, err := client.Do(req)
		must(err)
		must(res.Body.Close())
		wire := <-captured
		wire["name"] = c.name
		requests = append(requests, wire)
	}
	pub, err := x509.MarshalPKIXPublicKey(key.Public())
	must(err)
	// Preserve the original flat vector interface for existing tests.
	fixture := requests[0]
	fixture["source"] = "Woodpecker v3.18.0 utils/http.go client profile / github.com/yaronf/httpsign v0.5.2; captured loopback HTTP"
	fixture["public_key"] = string(pem.EncodeToMemory(&pem.Block{Type: "PUBLIC KEY", Bytes: pub}))
	// Copy before adding the requests array to avoid a cyclic map.
	first := make(map[string]interface{})
	for k, v := range fixture {
		first[k] = v
	}
	requests[0] = first
	fixture["requests"] = requests
	// A genuinely valid Ed25519 signature using the older Cavage wire format.
	legacyBody := fixture["body"].(string)
	hash := sha256.Sum256([]byte(legacyBody))
	digest := "SHA-256=" + base64.StdEncoding.EncodeToString(hash[:])
	date := "Tue, 24 Nov 2026 12:00:00 GMT"
	base := "(request-target): post /ciconfig\ndate: " + date + "\ndigest: " + digest
	sig := base64.StdEncoding.EncodeToString(ed25519.Sign(key, []byte(base)))
	fixture["legacy"] = map[string]interface{}{
		"body": legacyBody, "date": date, "digest": digest, "signature_base": base, "signature_bytes": sig,
		"signature": `keyId="woodpecker-ci-extensions",algorithm="ed25519",headers="(request-target) date digest",signature="` + sig + `"`,
	}
	result, err := json.MarshalIndent(fixture, "", "  ")
	must(err)
	fmt.Println(string(result))
}
func must(err error) {
	if err != nil {
		panic(err)
	}
}
