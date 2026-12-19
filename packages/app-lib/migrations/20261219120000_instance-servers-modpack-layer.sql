-- The modpack layer above position 0 whose servers.dat added a modpack server; NULL for layer 0. Lets a layer update replace, and a layer removal drop, only that layer's servers.
ALTER TABLE instance_servers ADD COLUMN modpack_layer_id TEXT NULL;
