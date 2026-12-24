import socket
import struct
import sys
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "scripts"))
import bottreas_verify as bv


class BottreasVerifyTest(unittest.TestCase):
    def test_stun_binding_response_encodes_xor_mapped_address(self):
        tx_id = b"\x01\x02\x03\x04\x05\x06\x07\x08\x09\x0a\x0b\x0c"
        req = struct.pack("!HHI", 0x0001, 0, bv.STUN_MAGIC_COOKIE) + tx_id
        resp = bv.build_stun_binding_response(req, "127.0.0.1", 54321)
        self.assertIsNotNone(resp)
        assert resp is not None
        msg_type, length, cookie = struct.unpack("!HHI", resp[:8])
        self.assertEqual(msg_type, 0x0101)
        self.assertEqual(length, 12)
        self.assertEqual(cookie, bv.STUN_MAGIC_COOKIE)
        self.assertEqual(resp[8:20], tx_id)

        attr_type, attr_len, _res, family, x_port, x_ip = struct.unpack("!HHBBHI", resp[20:32])
        self.assertEqual(attr_type, 0x0020)
        self.assertEqual(attr_len, 8)
        self.assertEqual(family, 0x01)
        self.assertEqual(x_port ^ (bv.STUN_MAGIC_COOKIE >> 16), 54321)
        self.assertEqual(socket.inet_ntoa(struct.pack("!I", x_ip ^ bv.STUN_MAGIC_COOKIE)), "127.0.0.1")

    def test_local_stun_and_canary_servers_work_end_to_end(self):
        stun = bv.LocalStunServer()
        canary = bv.LoopbackCanaryServer()
        stun.start()
        canary.start()
        try:
            sock = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
            sock.settimeout(2.0)
            req = struct.pack("!HHI", 0x0001, 0, bv.STUN_MAGIC_COOKIE) + b"a" * 12
            sock.sendto(req, ("127.0.0.1", stun.port))
            data, _ = sock.recvfrom(1024)
            sock.close()
            self.assertEqual(struct.unpack("!H", data[:2])[0], 0x0101)
            self.assertEqual(len(stun.hits), 1)

            with socket.create_connection(("127.0.0.1", canary.port), timeout=2.0) as tcp:
                reply = tcp.recv(64)
            self.assertIn(b"200 OK", reply)
            self.assertEqual(canary.connections, 1)
        finally:
            stun.stop()
            canary.stop()

    def test_sample_profile_contains_required_pillar1_fields(self):
        p = bv.sample_profile("unit-seed")
        self.assertEqual(p["version"], 1)
        self.assertEqual(p["seed"], "unit-seed")
        self.assertEqual(p["webgpu"]["mode"], "block")
        self.assertIn("MAX_TEXTURE_SIZE", p["webgl"]["params"])


if __name__ == "__main__":
    unittest.main()
